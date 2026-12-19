use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tracing::{debug, info};
use walkdir::WalkDir;

use crate::config::JestConfig;
use crate::rjest_util;
use crate::transform::{ImportResolver, Transformer};

/// How long to cache discovery results before re-scanning
const DISCOVERY_CACHE_TTL: Duration = Duration::from_secs(5);

// Global discovery cache
lazy_static::lazy_static! {
    static ref DISCOVERY_CACHE: Arc<RwLock<DiscoveryCache>> = Arc::new(RwLock::new(DiscoveryCache::new()));
}

/// Cached discovery result
struct CachedDiscovery {
    test_files: Vec<PathBuf>,
    timestamp: Instant,
    config_hash: u64,
}

/// Cache for test file discovery
struct DiscoveryCache {
    entries: HashMap<PathBuf, CachedDiscovery>,
}

impl DiscoveryCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    fn get(&self, root: &Path, config_hash: u64) -> Option<Vec<PathBuf>> {
        if let Some(entry) = self.entries.get(root) {
            if entry.config_hash == config_hash && entry.timestamp.elapsed() < DISCOVERY_CACHE_TTL {
                debug!("Discovery cache hit for {}", root.display());
                return Some(entry.test_files.clone());
            }
        }
        None
    }

    fn set(&mut self, root: PathBuf, test_files: Vec<PathBuf>, config_hash: u64) {
        self.entries.insert(
            root,
            CachedDiscovery {
                test_files,
                timestamp: Instant::now(),
                config_hash,
            },
        );
    }

    fn invalidate(&mut self, root: &Path) {
        self.entries.remove(root);
    }
}

/// Invalidate discovery cache for a root directory
pub fn invalidate_discovery_cache(root: &Path) {
    if let Ok(mut cache) = DISCOVERY_CACHE.write() {
        cache.invalidate(root);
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
        // Check cache first
        if let Ok(cache) = DISCOVERY_CACHE.read() {
            if let Some(cached) = cache.get(&self.config.root_dir, self.config_hash) {
                info!("Using cached discovery ({} files)", cached.len());
                return Ok(cached);
            }
        }

        // Perform actual discovery
        let test_files = self.discover_tests()?;

        // Cache the results
        if let Ok(mut cache) = DISCOVERY_CACHE.write() {
            cache.set(
                self.config.root_dir.clone(),
                test_files.clone(),
                self.config_hash,
            );
        }

        Ok(test_files)
    }

    /// Actually discover test files (uncached)
    fn discover_tests(&self) -> Result<Vec<PathBuf>> {
        let mut test_files = HashSet::new();

        for root in &self.config.roots {
            let root_path = if root.is_absolute() {
                root.clone()
            } else {
                self.config.root_dir.join(root)
            };

            debug!("Searching for tests in {}", root_path.display());

            if !root_path.exists() {
                debug!("Root path does not exist: {}", root_path.display());
                continue;
            }

            for entry in WalkDir::new(&root_path)
                .follow_links(true)
                .into_iter()
                .filter_entry(|e| !is_hidden(e) && !is_node_modules(e))
            {
                let entry = match entry {
                    Ok(e) => e,
                    Err(_) => continue,
                };

                if !entry.file_type().is_file() {
                    continue;
                }

                let path = entry.path();

                // Check if file has a valid extension
                if !has_valid_extension(path, &self.config.module_file_extensions) {
                    continue;
                }

                // Check if file matches test patterns
                if self.config.is_test_file(path) {
                    debug!("Found test file: {}", path.display());
                    test_files.insert(path.to_path_buf());
                }
            }
        }

        let mut result: Vec<PathBuf> = test_files.into_iter().collect();
        result.sort();

        info!("Discovered {} test files", result.len());
        Ok(result)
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
        // The short-lived discovery cache may predate a newly added or
        // renamed test. Keep transform entries, but refresh the graph roots.
        invalidate_discovery_cache(&self.config.root_dir);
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
    for root in &config.roots {
        root.to_string_lossy().hash(&mut hasher);
    }
    for ext in &config.module_file_extensions {
        ext.hash(&mut hasher);
    }
    for pattern in &config.test_match {
        pattern.hash(&mut hasher);
    }
    for regex in &config.test_regex {
        regex.hash(&mut hasher);
    }

    hasher.finish()
}

fn is_hidden(entry: &walkdir::DirEntry) -> bool {
    entry
        .file_name()
        .to_str()
        .map(|s| s.starts_with('.'))
        .unwrap_or(false)
}

fn is_node_modules(entry: &walkdir::DirEntry) -> bool {
    entry
        .file_name()
        .to_str()
        .map(|s| s == "node_modules")
        .unwrap_or(false)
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
    fn test_is_hidden() {
        // Create a temp directory structure to test is_hidden
        let temp_dir = TempDir::new().unwrap();
        let base = temp_dir.path();

        // Create a hidden file
        let hidden_path = base.join(".hidden");
        fs::write(&hidden_path, "").unwrap();

        // Create a normal file
        let normal_path = base.join("normal.txt");
        fs::write(&normal_path, "").unwrap();

        // Create a nested hidden file
        let nested_hidden = base.join("subdir").join(".gitignore");
        fs::create_dir_all(nested_hidden.parent().unwrap()).unwrap();
        fs::write(&nested_hidden, "").unwrap();

        // Test using walkdir to get DirEntry objects
        for entry in walkdir::WalkDir::new(base) {
            let entry = entry.unwrap();
            if entry.file_name().to_string_lossy() == ".hidden" {
                assert!(is_hidden(&entry), "Hidden file should be detected");
            } else if entry.file_name().to_string_lossy() == "normal.txt" {
                assert!(
                    !is_hidden(&entry),
                    "Normal file should not be detected as hidden"
                );
            }
        }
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
