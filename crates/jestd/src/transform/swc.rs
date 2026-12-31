use super::imports::{Import, Imports};
use anyhow::{ensure, Context, Result};
use std::collections::HashMap;
use std::path::Path;
use swc_common::comments::{Comments, SingleThreadedComments};
use swc_common::errors::{Handler, HANDLER};
use swc_common::sync::Lrc;
use swc_common::{FileName, Globals, Mark, SourceMap, Spanned, SyntaxContext, GLOBALS};
use swc_ecma_ast::{
    CallExpr, ClassMember, EsVersion, Id, ImportSpecifier, KeyValueProp, Module, ModuleDecl,
    ModuleItem, Pass, Program, Prop, PropName,
};
use swc_ecma_codegen::text_writer::JsWriter;
use swc_ecma_codegen::Emitter;
use swc_ecma_ext_transforms::jest::jest;
use swc_ecma_parser::{parse_file_as_program, EsSyntax, Syntax, TsSyntax};
use swc_ecma_transforms_base::fixer::fixer;
use swc_ecma_transforms_base::helpers::{inject_helpers, Helpers, HELPERS};
use swc_ecma_transforms_base::hygiene::hygiene;
use swc_ecma_transforms_base::rename::rename;
use swc_ecma_transforms_base::resolver;
use swc_ecma_transforms_module::common_js::{self, FeatureFlag};
use swc_ecma_transforms_module::path::Resolver;
use swc_ecma_transforms_proposal::decorators::{decorators, Config as DecoratorConfig};
use swc_ecma_transforms_react::{react, Options, Runtime};
use swc_ecma_transforms_typescript::strip;
use swc_ecma_visit::{VisitMut, VisitMutWith, VisitWith};

fn syntax_for(path: &Path) -> Option<Syntax> {
    let extension = path.extension()?.to_str()?;
    match extension {
        "ts" | "mts" | "cts" | "tsx" => Some(Syntax::Typescript(TsSyntax {
            tsx: extension == "tsx",
            decorators: true,
            no_early_errors: true,
            ..Default::default()
        })),
        "js" | "jsx" | "mjs" | "cjs" => Some(Syntax::Es(EsSyntax {
            jsx: true,
            decorators: true,
            decorators_before_export: true,
            allow_return_outside_function: true,
            ..Default::default()
        })),
        _ => None,
    }
}

fn parse(
    path: &Path,
    source: String,
    syntax: Syntax,
    cm: &SourceMap,
    comments: Option<&dyn Comments>,
) -> Result<(Program, Vec<Import>)> {
    let file = cm.new_source_file(Lrc::new(FileName::Real(path.into())), source);
    let mut errors = Vec::new();
    let program = parse_file_as_program(&file, syntax, EsVersion::Es2022, comments, &mut errors)
        .and_then(|program| match errors.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(program),
        })
        .map_err(|error| {
            let loc = cm.lookup_char_pos(error.span().lo);
            anyhow::anyhow!(
                "{}:{}:{}: {}",
                path.display(),
                loc.line,
                loc.col_display + 1,
                error.kind().msg()
            )
        })?;
    let mut imports = Imports {
        dir: path.parent().unwrap_or(Path::new("")),
        edges: vec![],
    };
    program.visit_with(&mut imports);
    Ok((program, imports.edges))
}

pub(super) fn imports(path: &Path, source: String) -> Result<Vec<Import>> {
    let Some(syntax) = syntax_for(path) else {
        return Ok(vec![]);
    };
    GLOBALS.set(&Globals::default(), || {
        let (_, imports) = parse(path, source, syntax, &SourceMap::default(), None)?;
        Ok(imports)
    })
}

pub(super) fn compile(path: &Path, source: String) -> Result<(String, Vec<Import>)> {
    let Some(syntax) = syntax_for(path) else {
        return Ok((source, vec![]));
    };

    let cm = Lrc::new(SourceMap::default());
    let handler = Handler::with_emitter_writer(Box::new(std::io::stderr()), Some(cm.clone()));
    let comments = SingleThreadedComments::default();
    let mut buf = Vec::with_capacity(source.len());

    // Marks and helper usage belong to one file. Both Rayon jobs and synchronous
    // worker requests can enter here on threads without any SWC scopes.
    GLOBALS.set(&Globals::default(), || {
        let (mut program, imports) = parse(path, source, syntax, &cm, Some(&comments))?;
        HANDLER.set(&handler, || {
            HELPERS.set(&Helpers::new(false), || {
                lower(&mut program, syntax, cm.clone(), &comments);
            });
        });
        ensure!(
            !handler.has_errors(),
            "SWC failed to transform {}",
            path.display()
        );

        let mut emitter = Emitter {
            cfg: Default::default(),
            cm: cm.clone(),
            comments: Some(&comments),
            wr: JsWriter::new(cm, "\n", &mut buf, None),
        };
        emitter
            .emit_program(&program)
            .context("Failed to emit JavaScript")?;
        Ok((String::from_utf8(buf)?, imports))
    })
}

fn lower(
    program: &mut Program,
    syntax: Syntax,
    cm: Lrc<SourceMap>,
    comments: &SingleThreadedComments,
) {
    // SWC's CommonJS pass skips scripts, even those with dynamic import().
    // Preserve script semantics while lowering those calls to worker require().
    let is_module = program.is_module();
    if let Program::Script(script) = program {
        *program = Program::Module(Module {
            span: script.span,
            shebang: script.shebang.take(),
            body: std::mem::take(&mut script.body)
                .into_iter()
                .map(Into::into)
                .collect(),
        });
    }

    let unresolved = Mark::new();
    let top_level = Mark::new();
    resolver(unresolved, top_level, syntax.typescript()).process(program);

    // Metadata needs the original annotations (including constructor types).
    decorators(DecoratorConfig {
        legacy: true,
        emit_metadata: syntax.typescript(),
        use_define_for_class_fields: false,
    })
    .process(program);
    if syntax.typescript() {
        strip(unresolved, top_level).process(program);
        program.visit_mut_with(&mut LegacyFields);
    }
    if syntax.jsx() {
        react(
            cm,
            Some(comments),
            Options {
                runtime: Some(Runtime::Automatic),
                ..Default::default()
            },
            top_level,
            unresolved,
        )
        .process(program);
    }

    use_worker_jest(program, unresolved);
    common_js::common_js(
        Resolver::Default,
        unresolved,
        common_js::Config {
            strict_mode: is_module,
            allow_top_level_this: !is_module,
            ..Default::default()
        },
        FeatureFlag::default(),
    )
    .process(program);
    // CommonJS generates require() statements and can request interop helpers.
    // Hoist mocks ahead of those loads, then inline all requested helpers.
    jest().process(program);
    inject_helpers(unresolved).process(program);
    program.visit_mut_with(&mut ConfigurableExports);
    hygiene().process(program);
    fixer(Some(comments)).process(program);
}

// With legacy TS fields, an uninitialized public declaration must not shadow
// a prototype getter or add a new key to every DTO. Keep computed key effects.
struct LegacyFields;

impl VisitMut for LegacyFields {
    fn visit_mut_class_members(&mut self, members: &mut Vec<ClassMember>) {
        members.retain(|member| {
            !matches!(member, ClassMember::ClassProp(prop)
                if prop.value.is_none() && !prop.key.is_computed())
        });
        members.visit_mut_children_with(self);
    }
}

// The worker supplies the same per-file Jest object as a wrapper parameter and
// through @jest/globals. Bind named imports to the parameter so hoisted calls
// do not need to evaluate require("@jest/globals") first.
fn use_worker_jest(program: &mut Program, unresolved: Mark) {
    let Program::Module(module) = program else {
        return;
    };
    let mut aliases = HashMap::default();
    for item in &mut module.body {
        let ModuleItem::ModuleDecl(ModuleDecl::Import(import)) = item else {
            continue;
        };
        if import.src.value != "@jest/globals" {
            continue;
        }
        import.specifiers.retain(|specifier| {
            let ImportSpecifier::Named(named) = specifier else {
                return true;
            };
            let is_jest = match &named.imported {
                Some(imported) => *imported.atom() == "jest",
                None => named.local.sym == "jest",
            };
            if is_jest {
                let global: Id = ("jest".into(), SyntaxContext::empty().apply_mark(unresolved));
                aliases.insert(named.local.to_id(), global);
            }
            !is_jest
        });
    }
    if !aliases.is_empty() {
        rename(&aliases).process(program);
    }
}

/// Allow jest.spyOn to replace and restore SWC's live export getters. Never
/// change user-authored descriptors or the __esModule marker.
struct ConfigurableExports;

impl VisitMut for ConfigurableExports {
    fn visit_mut_call_expr(&mut self, call: &mut CallExpr) {
        call.visit_mut_children_with(self);
        if !call.span.is_dummy() || call.args.len() != 3 {
            return;
        }
        let Some(member) = call.callee.as_expr().and_then(|expr| expr.as_member()) else {
            return;
        };
        if !member.obj.is_ident_ref_to("Object") || !member.prop.is_ident_with("defineProperty") {
            return;
        }
        let Some(descriptor) = call.args[2].expr.as_mut_object() else {
            return;
        };
        if descriptor.props.iter().any(|prop| {
            prop.as_prop()
                .and_then(|prop| prop.as_key_value())
                .and_then(|pair| pair.key.as_ident())
                .is_some_and(|name| name.sym == "get")
        }) {
            let configurable = Prop::KeyValue(KeyValueProp {
                key: PropName::Ident("configurable".into()),
                value: Box::new(true.into()),
            });
            descriptor.props.push(configurable.into());
        }
    }
}
