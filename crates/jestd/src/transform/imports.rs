use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use swc_ecma_ast::{CallExpr, Callee, ExportAll, Expr, ImportDecl, Lit, NamedExport, Str};
use swc_ecma_visit::{Visit, VisitWith};

/// Cache both the request and the target. Adding a file can change the
/// resolution of an unchanged importer (e.g. ./foo.js vs ./foo/index.js).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Import {
    request: PathBuf,
    pub target: Option<PathBuf>,
}

/// Resolve local files as well as directory entry points. Only read
/// package metadata inside the invocation root.
pub(crate) struct Resolver<'a> {
    pub root: &'a Path,
    pub extensions: &'a [String],
    pub removed: &'a std::collections::HashSet<PathBuf>,
}

impl Resolver<'_> {
    fn file(&self, path: &Path) -> Option<PathBuf> {
        if path.is_file() {
            return path.canonicalize().ok();
        }
        if !self.removed.is_empty() {
            // A rename may have removed an entire directory. Resolve ..
            // and symlinks in the closest surviving parent.
            for parent in path.ancestors().skip(1) {
                if let Ok(dir) = parent.canonicalize() {
                    let old = dir.join(path.strip_prefix(parent).ok()?);
                    return self.removed.contains(&old).then_some(old);
                }
            }
        }
        None
    }

    fn with_extensions(&self, path: &Path) -> Option<PathBuf> {
        self.file(path).or_else(|| {
            self.extensions.iter().find_map(|ext| {
                let mut name = path.as_os_str().to_owned();
                name.push(".");
                name.push(ext);
                self.file(Path::new(&name))
            })
        })
    }

    fn main_entry(&self, base: &Path, dependencies: &mut Vec<PathBuf>) -> Option<PathBuf> {
        let package = self.file(&base.join("package.json"))?;
        if package.starts_with(self.root) {
            dependencies.push(package.clone());
        }
        if !package.starts_with(self.root) || !package.is_file() {
            return None;
        }
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(package).ok()?).ok()?;
        let main = base.join(json.get("main")?.as_str()?);
        self.with_extensions(&main)
            .or_else(|| self.with_extensions(&main.join("index")))
    }

    pub(super) fn resolve(
        &self,
        import: &Import,
        dependencies: &mut Vec<PathBuf>,
    ) -> Option<PathBuf> {
        let base = &import.request;
        self.with_extensions(base)
            .or_else(|| self.main_entry(base, dependencies))
            .or_else(|| self.with_extensions(&base.join("index")))
    }
}

pub(super) struct Imports<'a> {
    pub dir: &'a Path,
    pub edges: Vec<Import>,
}

impl Imports<'_> {
    fn add(&mut self, specifier: &Str) {
        self.add_path(&specifier.value.to_string_lossy());
    }

    fn add_path(&mut self, specifier: &str) {
        let path = Path::new(specifier);
        if path.starts_with(".") || path.starts_with("..") || path.is_absolute() {
            self.edges.push(Import {
                request: self.dir.join(path),
                target: None,
            });
        }
    }
}

impl Visit for Imports<'_> {
    fn visit_import_decl(&mut self, node: &ImportDecl) {
        self.add(&node.src);
    }

    fn visit_ts_external_module_ref(&mut self, node: &swc_ecma_ast::TsExternalModuleRef) {
        self.add(&node.expr);
    }

    fn visit_export_all(&mut self, node: &ExportAll) {
        self.add(&node.src);
    }

    fn visit_named_export(&mut self, node: &NamedExport) {
        if let Some(src) = &node.src {
            self.add(src);
        }
    }

    fn visit_call_expr(&mut self, node: &CallExpr) {
        let is_import = match &node.callee {
            Callee::Import(_) => true,
            Callee::Expr(expr) => matches!(&**expr, Expr::Ident(id) if id.sym == "require"),
            _ => false,
        };
        if is_import {
            match node.args.first().map(|arg| &*arg.expr) {
                Some(Expr::Lit(Lit::Str(src))) => self.add(src),
                Some(Expr::Tpl(tpl)) if tpl.exprs.is_empty() => {
                    if let Some(src) = tpl.quasis.first().and_then(|q| q.cooked.as_ref()) {
                        self.add_path(&src.to_string_lossy());
                    }
                }
                _ => {}
            }
        }
        node.visit_children_with(self);
    }
}
