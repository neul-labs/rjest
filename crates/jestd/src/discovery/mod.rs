use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};
use std::{fs, io};
use tracing::{debug, info};
use walkdir::WalkDir;

use crate::config::JestConfig;
use crate::rjest_util;
use crate::transform::{ImportResolver, Transformer};

lazy_static::lazy_static! {
    static ref DISCOVERY_CACHE: RwLock<HashMap<PathBuf, Arc<CachedDiscovery>>> =
        RwLock::new(HashMap::new());
}

struct CachedDiscovery {
    test_files: Vec<PathBuf>,
    directories: Vec<(PathBuf, DirectoryState)>,
    config_hash: u64,
}

/// Keep every visited directory, including empty ones. Creating a subtree
/// changes its nearest existing parent even if no known test file changed.
#[derive(PartialEq)]
enum DirectoryState {
    Missing,
    Modified(SystemTime),
    Recent(Vec<(OsString, fs::FileType)>),
}

impl DirectoryState {
    fn read(path: &Path) -> io::Result<Self> {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::Missing),
            Err(err) => return Err(err),
        };
        if !metadata.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let modified = metadata.modified()?;
        // Two edits can share a filesystem timestamp. Until the timestamp
        // is safely in the past, compare immediate names and types as well.
        if modified
            .elapsed()
            .is_ok_and(|age| age >= Duration::from_secs(2))
        {
            return Ok(Self::Modified(modified));
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            entries.push((entry.file_name(), entry.file_type()?));
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Ok(Self::Recent(entries))
    }
}

/// Discover test files in a project based on Jest configuration
pub struct TestDiscovery {
    config: JestConfig,
    config_hash: u64,
}

impl TestDiscovery {
    pub fn new(config: JestConfig) -> Self {
        // Compute a hash of the config for cache invalidation
        let config_hash = compute_config_hash(&config);
        Self {
            config,
            config_hash,
        }
    }

    /// Find all test files matching the configuration
    pub fn find_tests(&self) -> Result<Vec<PathBuf>> {
        // Release the global lock before checking the filesystem.
        let cached = DISCOVERY_CACHE
            .read()
            .ok()
            .and_then(|cache| cache.get(&self.config.root_dir).cloned());
        if let Some(cached) = cached {
            if cached.config_hash == self.config_hash
                && cached.directories.iter().all(|(path, state)| {
                    DirectoryState::read(path).is_ok_and(|current| current == *state)
                })
            {
                info!("Using cached discovery ({} files)", cached.test_files.len());
                return Ok(cached.test_files.clone());
            }
        }

        self.discover_tests()
    }

    fn roots(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.config
            .roots
            .iter()
            .map(|root| self.config.root_dir.join(root))
    }

    fn is_test(&self, path: &Path) -> bool {
        has_valid_extension(path, &self.config.module_file_extensions)
            && self.config.is_test_file(path)
    }

    fn discover_tests(&self) -> Result<Vec<PathBuf>> {
        let mut test_files = HashSet::new();
        let mut directories = Vec::new();
        let mut cacheable = true;

        for root_path in self.roots() {
            debug!("Searching for tests in {}", root_path.display());
            if matches!(root_path.try_exists(), Ok(false)) {
                directories.push((root_path, DirectoryState::Missing));
                continue;
            }
            for entry in WalkDir::new(&root_path)
                .follow_links(true)
                .into_iter()
                .filter_entry(|e| is_visible(e.file_name()))
            {
                let Ok(entry) = entry else {
                    // Preserve best-effort discovery, but never cache a partial walk.
                    cacheable = false;
                    continue;
                };

                let path = entry.path();
                if entry.file_type().is_dir() {
                    match DirectoryState::read(path) {
                        Ok(DirectoryState::Missing) | Err(_) => cacheable = false,
                        Ok(state) => directories.push((path.to_owned(), state)),
                    }
                } else if entry.file_type().is_file() {
                    // A link target or a single-file root can disappear without
                    // changing the timestamp of any directory we visited.
                    if entry.path_is_symlink() || entry.depth() == 0 {
                        cacheable = false;
                    }
                    if self.is_test(path) {
                        debug!("Found test file: {}", path.display());
                        test_files.insert(path.to_owned());
                    }
                }
            }
        }

        let mut result: Vec<PathBuf> = test_files.into_iter().collect();
        result.sort();

        if cacheable {
            if let Ok(mut cache) = DISCOVERY_CACHE.write() {
                cache.insert(
                    self.config.root_dir.clone(),
                    Arc::new(CachedDiscovery {
                        test_files: result.clone(),
                        directories,
                        config_hash: self.config_hash,
                    }),
                );
            }
        }
        info!("Discovered {} test files", result.len());
        Ok(result)
    }

    /// Resolve explicit absolute test paths. An empty selection means all tests.
    pub fn find_tests_by_path(&self, paths: &[String]) -> Result<Vec<PathBuf>> {
        if paths.is_empty() {
            return self.find_tests();
        }

        // The CLI's canonical invocation directory may use a Windows verbatim
        // prefix. Accept either spelling and return the path the walk would emit.
        let roots: Vec<_> = self
            .roots()
            .filter(|root| root.file_name().is_none_or(is_visible))
            .filter_map(|root| Some((root.canonicalize().ok()?, root)))
            .collect();
        let mut files = Vec::with_capacity(paths.len());
        for requested in paths {
            let path = Path::new(requested);
            let selected = roots.iter().find_map(|(canonical_root, root)| {
                let relative = path
                    .strip_prefix(root)
                    .or_else(|_| path.strip_prefix(canonical_root))
                    .ok()?;
                if !path.is_absolute() || !relative.iter().all(is_visible) {
                    return None;
                }
                let file = root.join(relative);
                (self.is_test(&file)
                    && file.is_file()
                    && file
                        .canonicalize()
                        .is_ok_and(|resolved| resolved.starts_with(canonical_root)))
                .then_some(file)
            });
            files.push(selected.ok_or_else(|| anyhow::anyhow!("Unknown test path: {requested}"))?);
        }
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Find tests matching specific patterns
    pub fn find_tests_matching(&self, patterns: &[String]) -> Result<Vec<PathBuf>> {
        if patterns.is_empty() {
            return self.find_tests();
        }

        let all_tests = self.find_tests()?;

        let filtered: Vec<PathBuf> = all_tests
            .into_iter()
            .filter(|path| {
                let path_str = path.to_string_lossy();
                patterns.iter().any(|pattern| {
                    // Simple substring match or glob
                    path_str.contains(pattern) || rjest_util::glob_match(pattern, &path_str)
                })
            })
            .collect();

        info!(
            "Filtered to {} test files matching patterns",
            filtered.len()
        );
        Ok(filtered)
    }

    /// Walk test dependencies once, then follow reverse edges from changed
    /// files. Shared dependencies and cycles need no special treatment.
    pub fn find_related_tests(
        &self,
        root: &Path,
        source_files: &[PathBuf],
        patterns: &[String],
        transformer: &Transformer,
    ) -> Result<Vec<PathBuf>> {
        if source_files.is_empty() {
            return Ok(Vec::new());
        }
        // CLI paths are relative to the invocation directory, even when a
        // project has a narrower Jest rootDir.
        let changed = source_files
            .iter()
            .map(|path| root.join(path))
            .map(|path| path.canonicalize().unwrap_or(path))
            .collect::<Vec<_>>();
        let removed = changed
            .iter()
            .filter(|path| !path.exists())
            .cloned()
            .collect::<HashSet<_>>();
        let resolver = ImportResolver {
            root,
            extensions: &self.config.module_file_extensions,
            removed: &removed,
        };
        let tests = self.find_tests_matching(patterns)?;
        let paths = tests
            .iter()
            .map(|path| path.canonicalize())
            .collect::<std::io::Result<Vec<_>>>()?;
        let mut pending = paths.clone();
        let mut seen = HashSet::new();
        let mut importers: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        while let Some(file) = pending.pop() {
            if !seen.insert(file.clone()) || removed.contains(&file) {
                continue;
            }
            if !matches!(
                file.extension().and_then(|e| e.to_str()),
                Some("js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts")
            ) {
                continue;
            }
            let dependencies = match transformer.dependencies(&file, &resolver) {
                Ok(dependencies) => dependencies,
                Err(err) => {
                    // The file itself and its importers are still selectable.
                    // Do not abort the entire run for a broken unrelated file.
                    tracing::warn!("Cannot collect imports for {}: {err}", file.display());
                    continue;
                }
            };
            for dependency in dependencies {
                if dependency.starts_with(root) {
                    importers
                        .entry(dependency.clone())
                        .or_default()
                        .push(file.clone());
                    pending.push(dependency);
                }
            }
        }

        let mut affected = HashSet::new();
        let mut pending = changed;
        while let Some(file) = pending.pop() {
            if let Some(parents) = importers.remove(&file) {
                pending.extend(parents);
            }
            affected.insert(file);
        }
        Ok(tests
            .into_iter()
            .zip(paths)
            .filter_map(|(test, path)| affected.contains(&path).then_some(test))
            .collect())
    }
}

/// Compute a hash of the config for cache invalidation
fn compute_config_hash(config: &JestConfig) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();

    // Hash key config fields that affect discovery
    config.roots.hash(&mut hasher);
    config.module_file_extensions.hash(&mut hasher);
    config.test_match.hash(&mut hasher);
    config.test_regex.hash(&mut hasher);
    config.test_path_ignore_patterns.hash(&mut hasher);

    hasher.finish()
}

fn is_visible(name: &OsStr) -> bool {
    !name.to_string_lossy().starts_with('.') && name != "node_modules"
}

fn has_valid_extension(path: &Path, extensions: &[String]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| extensions.iter().any(|e| e == ext))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_is_visible() {
        assert!(is_visible(OsStr::new("normal.txt")));
        assert!(!is_visible(OsStr::new(".hidden")));
        assert!(!is_visible(OsStr::new("node_modules")));
        assert!(!is_visible(OsStr::new("..")));
    }

    #[test]
    fn test_has_valid_extension() {
        let exts = vec!["ts".to_string(), "tsx".to_string(), "js".to_string()];
        assert!(has_valid_extension(Path::new("foo.ts"), &exts));
        assert!(has_valid_extension(Path::new("foo.tsx"), &exts));
        assert!(has_valid_extension(Path::new("foo.js"), &exts));
        assert!(!has_valid_extension(Path::new("foo.rs"), &exts));
        assert!(!has_valid_extension(Path::new("foo"), &exts));
    }

    struct Project {
        dir: TempDir,
        discovery: TestDiscovery,
        transformer: Transformer,
    }

    impl Project {
        fn new() -> Self {
            let dir = TempDir::with_prefix("related").unwrap();
            let root = dir.path();
            let mut config: JestConfig = serde_json::from_value(serde_json::json!({
                "rootDir": root, "roots": [root], "testMatch": [],
                "testRegex": [r"\.test\.[jt]s$"], "testPathIgnorePatterns": [],
                "moduleFileExtensions": ["js", "ts", "json"], "moduleDirectories": ["node_modules"],
                "transformIgnorePatterns": [], "testEnvironment": "node", "coverageDirectory": "coverage",
                "coveragePathIgnorePatterns": [], "coverageReporters": [], "maxWorkers": 1
            })).unwrap();
            config.compile_patterns();
            let transformer = Transformer::new(&root.join(".cache")).unwrap();
            Self {
                dir,
                discovery: TestDiscovery::new(config),
                transformer,
            }
        }

        fn write(&self, name: &str, code: &str) -> PathBuf {
            let path = self.dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, code).unwrap();
            path
        }

        fn with_roots() -> Self {
            let mut p = Self::new();
            let mut config = p.discovery.config;
            config.roots = vec!["cases".into(), p.dir.path().join("more")];
            config.module_file_extensions = vec!["js".into()];
            config.test_path_ignore_patterns = vec![r"[/\\]ignored[/\\]".into()];
            config.patterns = None;
            config.compile_patterns();
            p.discovery = TestDiscovery::new(config);
            p
        }

        fn exact(&self, paths: &[&Path]) -> Result<Vec<PathBuf>> {
            let paths = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            self.discovery.find_tests_by_path(&paths)
        }

        fn cached(&self) -> Arc<CachedDiscovery> {
            DISCOVERY_CACHE.read().unwrap()[self.dir.path()].clone()
        }

        fn related(&self, files: &[&str]) -> Vec<PathBuf> {
            let files = files.iter().map(PathBuf::from).collect::<Vec<_>>();
            self.discovery
                .find_related_tests(
                    &self.dir.path().canonicalize().unwrap(),
                    &files,
                    &[],
                    &self.transformer,
                )
                .unwrap()
        }
    }

    #[test]
    fn filtered_and_all_test_runs_share_an_unfiltered_cache() {
        let p = Project::with_roots();
        let a = p.write("cases/alpha.test.js", "");
        let b = p.write("more/beta.test.js", "");
        assert_eq!(
            p.discovery
                .find_tests_matching(&["alpha.test.js".into()])
                .unwrap(),
            std::slice::from_ref(&a)
        );
        let cached = p.cached();
        assert_eq!(p.exact(&[]).unwrap(), [a, b.clone()]);
        assert!(Arc::ptr_eq(&cached, &p.cached()));
        assert_eq!(p.exact(&[&b, &b]).unwrap(), [b]);
    }

    #[test]
    fn discovery_tracks_new_roots_empty_directories_renames_and_deletions() {
        let p = Project::with_roots();
        fs::create_dir_all(p.dir.path().join("cases/empty")).unwrap();
        assert!(p.discovery.find_tests().unwrap().is_empty());
        let first = p.write("cases/empty/one.test.js", "");
        assert_eq!(
            p.discovery.find_tests().unwrap(),
            std::slice::from_ref(&first)
        );
        let renamed = first.with_file_name("two.test.js");
        fs::rename(&first, &renamed).unwrap();
        assert_eq!(
            p.discovery.find_tests().unwrap(),
            std::slice::from_ref(&renamed)
        );
        let nested = p.write("cases/empty/new/subdir/three.test.js", "");
        assert_eq!(
            p.discovery.find_tests().unwrap(),
            [nested.clone(), renamed.clone()]
        );
        fs::remove_file(renamed).unwrap();
        assert_eq!(
            p.discovery.find_tests().unwrap(),
            std::slice::from_ref(&nested)
        );
        let new_root = p.write("more/four.test.js", "");
        assert_eq!(p.discovery.find_tests().unwrap(), [nested, new_root]);
    }

    #[test]
    fn exact_selection_uses_live_paths_without_refreshing_the_project() {
        let p = Project::with_roots();
        let existing = p.write("cases/old.test.js", "");
        assert_eq!(
            p.exact(&[&existing]).unwrap(),
            std::slice::from_ref(&existing)
        );
        assert!(!DISCOVERY_CACHE.read().unwrap().contains_key(p.dir.path()));
        p.discovery.find_tests().unwrap();
        let cached = p.cached();
        let new = p.write("cases/new/nested/added.test.js", "");
        assert_eq!(
            p.exact(&[&existing, &new]).unwrap(),
            [new.clone(), existing.clone()]
        );
        let renamed = new.with_file_name("renamed.test.js");
        fs::rename(&new, &renamed).unwrap();
        assert!(p.exact(&[&existing, &new]).is_err());
        assert_eq!(p.exact(&[&renamed]).unwrap(), [renamed]);
        fs::remove_file(&existing).unwrap();
        assert!(p.exact(&[&existing]).is_err());
        assert!(Arc::ptr_eq(&cached, &p.cached()));
    }

    #[test]
    fn exact_selection_matches_globs_from_a_canonical_invocation_directory() {
        let p = Project::with_roots();
        let file = p.write("cases/nested/sample.test.js", "");
        let mut config = p.discovery.config;
        config.test_regex.clear();
        config.test_match = vec!["**/cases/**/*.test.js".into()];
        config.patterns = None;
        config.compile_patterns();
        let discovery = TestDiscovery::new(config);
        let requested = p
            .dir
            .path()
            .canonicalize()
            .unwrap()
            .join("cases/nested/sample.test.js");
        let paths = [
            requested.to_string_lossy().into_owned(),
            file.to_string_lossy().into_owned(),
        ];
        assert_eq!(
            discovery.find_tests_by_path(&paths).unwrap(),
            std::slice::from_ref(&file)
        );
        assert_eq!(discovery.find_tests().unwrap(), [file]);
    }

    #[test]
    fn exact_selection_rejects_an_entire_request_if_one_path_is_not_a_test() {
        let p = Project::with_roots();
        let good = p.write("cases/good.test.js", "");
        for invalid in [
            "cases/.hidden/hidden.test.js",
            "cases/node_modules/dependency.test.js",
            "cases/ignored/skipped.test.js",
            "cases/helper.js",
            "more/other.test.ts",
            "outside.test.js",
        ] {
            let path = p.write(invalid, "");
            assert!(p.exact(&[&good, &path]).is_err(), "accepted {invalid}");
        }
        let directory = p.dir.path().join("cases/dir.test.js");
        fs::create_dir(&directory).unwrap();
        assert!(p.exact(&[&directory]).is_err());
        assert!(p
            .exact(&[&p.dir.path().join("cases/../outside.test.js")])
            .is_err());
        assert!(p.exact(&[Path::new("good.test.js")]).is_err());
        assert_eq!(p.discovery.find_tests().unwrap(), [good]);
    }

    #[test]
    fn discovery_cache_respects_new_ignore_patterns() {
        let p = Project::with_roots();
        let test = p.write("cases/good.test.js", "");
        assert_eq!(p.discovery.find_tests().unwrap(), [test]);
        let mut config = p.discovery.config;
        config.test_path_ignore_patterns.push(r"good\.test".into());
        config.patterns = None;
        config.compile_patterns();
        assert!(TestDiscovery::new(config).find_tests().unwrap().is_empty());
    }

    #[test]
    fn follows_imports_not_filenames_or_directories() {
        let p = Project::new();
        let test = p.write("spec/cart.test.ts", "import '../src/checkout';");
        p.write("src/checkout.ts", "export const price = 1;");
        p.write("spec/checkout.test.ts", "// require('../src/checkout')");
        p.write("spec/unused.ts", "");
        assert_eq!(p.related(&["src/checkout.ts"]), std::slice::from_ref(&test));
        assert!(p.related(&["spec/unused.ts"]).is_empty());
        assert_eq!(p.related(&["spec/cart.test.ts"]), [test]);
    }

    #[test]
    fn follows_transitive_edges_through_cycles_and_shared_modules() {
        let p = Project::new();
        let a = p.write("a.test.js", "require('./lib');");
        let b = p.write("b.test.ts", "import('./lib');");
        p.write("lib/index.ts", "export * from './price.v2';");
        p.write(
            "lib/price.v2.ts",
            "import './index'; export {tax} from './tax';",
        );
        let tax = p.write("lib/tax.ts", "export const tax = 0;");
        assert_eq!(p.related(&["lib/tax.ts", "lib/index.ts"]), [a.clone(), b]);
        assert_eq!(
            p.discovery
                .find_related_tests(
                    &p.dir.path().canonicalize().unwrap(),
                    &[tax],
                    &["a.test".into()],
                    &p.transformer
                )
                .unwrap(),
            [a]
        );
    }

    #[test]
    fn refreshes_cached_edges_and_extension_resolution() {
        let p = Project::new();
        let test = p.write("cart.test.js", "require('./price');");
        p.write("price.ts", "export default 42;");
        assert_eq!(p.related(&["price.ts"]), std::slice::from_ref(&test));
        p.write("price.js", "module.exports = 21;");
        assert!(p.related(&["price.ts"]).is_empty());
        assert_eq!(p.related(&["price.js"]), [test]);
        p.write("cart.test.js", "const text = \"require('./price')\";");
        assert!(p.related(&["price.js"]).is_empty());
    }

    #[test]
    fn no_changed_files_or_no_tests() {
        let p = Project::new();
        p.write("price.js", "");
        assert!(p.related(&[]).is_empty());
        assert!(p.related(&["price.js"]).is_empty());
        let p = Project::new();
        p.write("cart.test.js", "");
        assert!(p.related(&[]).is_empty());
    }

    #[test]
    fn resolves_from_invocation_directory_and_preserves_executable_code() {
        let mut p = Project::new();
        let test = p.write(
            "spec/cart.test.ts",
            "import calc = require('../src/api'); calc();",
        );
        p.discovery.config.root_dir = p.dir.path().join("spec");
        p.write("src/api.ts", "export = () => 1;");
        assert_eq!(p.related(&["src/api.ts"]), std::slice::from_ref(&test));
        let file = test.canonicalize().unwrap();
        let compiled = p.transformer.transform(&file).unwrap().code.unwrap();
        assert!(compiled.contains("require("));
        assert_eq!(p.related(&["spec/cart.test.ts"]), [test]);
        assert_eq!(
            p.transformer.transform(&file).unwrap().code.unwrap(),
            compiled
        );
    }

    #[test]
    fn refreshes_the_test_list_when_tests_are_added_or_renamed() {
        let p = Project::new();
        p.write("value.js", "module.exports = 1;");
        assert!(p.related(&["value.js"]).is_empty());
        let test = p.write("late.test.js", "require('./value');");
        assert_eq!(p.related(&["value.js"]), std::slice::from_ref(&test));
        fs::rename(test, p.dir.path().join("late.js")).unwrap();
        assert!(p.related(&["value.js"]).is_empty());
    }

    #[test]
    fn follows_local_main_and_the_old_path_after_rename() {
        let p = Project::new();
        let test = p.write("spec/cart.test.js", "require('../src/item');");
        p.write("src/item/index.js", "");
        p.write("src/item/package.json", r#"{"main":"unit price.js"}"#);
        let price = p.write("src/item/unit price.js", "");
        assert!(p.related(&["src/item/index.js"]).is_empty());
        assert_eq!(
            p.related(&["src/item/package.json"]),
            std::slice::from_ref(&test)
        );
        assert_eq!(
            p.related(&["src/item/unit price.js"]),
            std::slice::from_ref(&test)
        );
        fs::rename(price, p.dir.path().join("other.js")).unwrap();
        assert_eq!(p.related(&["src/item/unit price.js", "other.js"]), [test]);
    }

    #[test]
    fn syntax_errors_do_not_block_other_tests() {
        let p = Project::new();
        let good = p.write("good.test.js", "require('./value');");
        let bad = p.write("bad.test.js", "const x = ;");
        p.write("value.js", "const y = ;");
        assert_eq!(p.related(&["value.js"]), [good]);
        assert_eq!(p.related(&["bad.test.js"]), [bad]);
    }

    #[test]
    fn follows_static_templates_when_a_directory_moves() {
        let p = Project::new();
        let test = p.write("spec/checkout.test.js", "require(`../src/lib/price`);");
        p.write("spec/unrelated.test.js", "require(`../src/lib/${name}`);");
        p.write("src/lib/price.js", "");
        fs::rename(p.dir.path().join("src/lib"), p.dir.path().join("src/new")).unwrap();
        assert_eq!(p.related(&["src/lib/price.js", "src/new/price.js"]), [test]);
    }
}
