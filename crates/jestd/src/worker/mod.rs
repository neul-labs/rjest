use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[allow(unused_imports)]
use tracing::{debug, info, warn};

use crate::config::{MapperTarget, TransformEntry};
use crate::transform::{TransformResult, Transformer};
use indexmap::IndexMap;
use rjest_protocol::{WorkerHealth, WorkerState};

mod scheduler;

/// Maximum number of tests a worker can run before being recycled
const MAX_TESTS_PER_WORKER: u64 = 100;

/// Default maximum number of workers in the pool
const DEFAULT_MAX_WORKERS: usize = 4;

/// Get the configured maximum number of workers from environment variable
/// or return the default value
fn get_max_workers_from_env() -> usize {
    std::env::var("RJEST_MAX_WORKERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MAX_WORKERS)
}

/// How long a worker can be idle before being killed (60 seconds)
const WORKER_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Request to run a test file
#[derive(Debug, Serialize)]
struct RunRequest {
    #[serde(rename = "type")]
    req_type: String,
    path: String,
    code: String,
    config: WorkerConfig,
}

/// Worker configuration passed to each test run
#[derive(Debug, Clone, Serialize)]
pub struct WorkerConfig {
    pub root_dir: PathBuf,
    pub ci: bool,
    #[serde(skip)]
    pub worker_limit: usize,
    pub coverage_dir: Option<PathBuf>,
    pub module_name_mapper: IndexMap<String, MapperTarget>,
    pub transform: IndexMap<String, TransformEntry>,
    pub setup_files: Vec<PathBuf>,
    pub setup_files_after_env: Vec<PathBuf>,
    pub test_timeout: u32,
    pub clear_mocks: bool,
    pub reset_mocks: bool,
    pub restore_mocks: bool,
    pub update_snapshots: bool,
    /// Regex pattern to filter test names
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_name_pattern: Option<String>,
}

/// Result from running a test file
#[derive(Debug, Clone, Deserialize)]
pub struct TestFileResult {
    pub path: String,
    pub passed: bool,
    pub duration_ms: u64,
    pub tests: Vec<TestResult>,
    pub snapshot_summary: Option<SnapshotSummary>,
}

/// Snapshot summary from a test file
#[derive(Debug, Clone, Deserialize, Default)]
pub struct SnapshotSummary {
    pub added: u32,
    pub updated: u32,
    pub matched: u32,
    pub unmatched: u32,
}

/// Result from a single test
#[derive(Debug, Clone, Deserialize)]
pub struct TestResult {
    pub name: String,
    pub status: String,
    pub duration_ms: u64,
    pub error: Option<TestError>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TestError {
    pub message: String,
    pub stack: Option<String>,
    pub diff: Option<String>,
}

/// A single worker process running in its own thread
struct Worker {
    process: Child,
    /// Number of tests this worker has executed
    tests_run: u64,
    /// Worker ID for tracking
    id: u32,
    /// Path to respawn
    worker_script: PathBuf,
    /// Current lifecycle state
    state: WorkerState,
    /// Path of the test currently being executed (when state is Running)
    current_test_path: Option<PathBuf>,
    /// Last time this worker was used
    last_activity: Instant,
}

impl Worker {
    fn spawn(worker_script: &Path, id: u32) -> Result<Self> {
        // Check if Node.js is available
        let node_path = crate::node_command()
            .arg("--version")
            .output()
            .context("Failed to execute Node.js. Is Node.js installed and in PATH?")?;

        if !node_path.status.success() {
            anyhow::bail!(
                "Node.js is installed but returned non-zero exit code: {}",
                node_path.status
            );
        }

        let process = crate::node_command()
            .arg(worker_script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context(format!(
                "Failed to spawn worker process (node version: {})",
                String::from_utf8_lossy(&node_path.stdout).trim()
            ))?;

        Ok(Self {
            process,
            tests_run: 0,
            id,
            worker_script: worker_script.to_path_buf(),
            state: WorkerState::Spawning,
            current_test_path: None,
            last_activity: Instant::now(),
        })
    }

    /// Check if this worker has been idle too long
    fn is_idle(&self) -> bool {
        matches!(self.state, WorkerState::Idle)
            && self.last_activity.elapsed() > WORKER_IDLE_TIMEOUT
    }

    /// Check if this worker should be recycled
    fn needs_recycle(&self) -> bool {
        matches!(self.state, WorkerState::Idle | WorkerState::Running)
            && self.tests_run >= MAX_TESTS_PER_WORKER
    }

    fn is_alive(&mut self) -> bool {
        match self.process.try_wait() {
            Ok(Some(_)) => {
                self.state = WorkerState::Dead;
                false
            }
            Ok(None) => !matches!(self.state, WorkerState::Dead),
            Err(_) => {
                self.state = WorkerState::Dead;
                false
            }
        }
    }

    /// Respawn this worker if dead or needs recycling
    fn ensure_alive(&mut self) -> Result<()> {
        // A failed exchange can leave an apparently live process with a
        // broken pipe. Never dispatch another file on that stream.
        if self.current_test_path.is_some() || !self.is_alive() || self.needs_recycle() {
            self.transition_to(WorkerState::Recycling);
            self.kill();
            self.tests_run = 0;
            self.current_test_path = None;

            let new_process = crate::node_command()
                .arg(&self.worker_script)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .context("Failed to respawn worker process")?;
            self.process = new_process;
            self.state = WorkerState::Spawning;
            self.ping()?;
            self.transition_to(WorkerState::Idle);
            debug!("Respawned worker {}", self.id);
        }
        Ok(())
    }

    /// Transition to a new state
    fn transition_to(&mut self, new_state: WorkerState) {
        if self.state != new_state {
            debug!("Worker {}: {:?} -> {:?}", self.id, self.state, new_state);
            self.state = new_state;
        }
    }

    fn run_test(
        &mut self,
        transform: &TransformResult,
        config: &WorkerConfig,
        transformer: &Transformer,
    ) -> Result<TestFileResult> {
        // Ensure worker is alive before running
        self.ensure_alive()?;

        // Transition to Running state
        self.transition_to(WorkerState::Running);
        self.current_test_path = Some(transform.original_path.clone());
        self.last_activity = Instant::now();

        let request = RunRequest {
            req_type: "run".to_string(),
            path: transform.original_path.to_string_lossy().to_string(),
            code: transform
                .code
                .clone()
                .context("Missing compiled test code")?,
            config: config.clone(),
        };

        // Send request
        let stdin = self.process.stdin.as_mut().context("No stdin")?;
        let request_json = serde_json::to_string(&request)?;
        writeln!(stdin, "{}", request_json)?;
        stdin.flush()?;

        // A synchronous CommonJS require can ask the same daemon to compile
        // a dependency. Keep the request on this worker's private pipes.
        let stdout = self.process.stdout.as_mut().context("No stdout")?;
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let response = loop {
            line.clear();
            anyhow::ensure!(reader.read_line(&mut line)? > 0, "Worker closed its pipe");
            let message: serde_json::Value = serde_json::from_str(&line)?;
            if message["type"] != "transform" {
                break message;
            }
            let path = Path::new(
                message["path"]
                    .as_str()
                    .context("Missing dependency path")?,
            );
            let compiled = match message["source"].as_str() {
                Some(source) => crate::transform::compile_instrumented(path, source.to_string()),
                None => transformer.transform(path).map(|result| result.code),
            };
            let reply = match compiled {
                Ok(output) => serde_json::json!({"code": output}),
                Err(error) => {
                    serde_json::json!({"error": format!("{}: {error:#}", path.display())})
                }
            };
            writeln!(stdin, "{reply}")?;
            stdin.flush()?;
        };

        self.tests_run += 1;
        self.current_test_path = None;
        self.transition_to(WorkerState::Idle);
        self.last_activity = Instant::now();

        // Parse response
        if response["type"] == "error" {
            anyhow::bail!(
                "Worker error: {}",
                response["message"].as_str().unwrap_or("Unknown error")
            );
        }

        let result: TestFileResult = serde_json::from_value(response)?;
        Ok(result)
    }

    /// Gracefully terminate the worker process
    /// Transitions: Running/Idle/Spawning -> Terminating -> Dead
    fn kill(&mut self) {
        if matches!(self.state, WorkerState::Dead | WorkerState::Terminating) {
            return;
        }
        self.transition_to(WorkerState::Terminating);

        #[cfg(unix)]
        {
            let pid = self.process.id();

            // Try graceful shutdown with SIGTERM first
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }

            // Wait up to 2 seconds for graceful shutdown
            let timeout = std::time::Duration::from_secs(2);
            let start = std::time::Instant::now();

            loop {
                match self.process.try_wait() {
                    Ok(Some(_)) => {
                        self.transition_to(WorkerState::Dead);
                        return;
                    }
                    Ok(None) => {
                        if start.elapsed() > timeout {
                            unsafe {
                                libc::kill(pid as libc::pid_t, libc::SIGKILL);
                            }
                            let _ = self.process.wait();
                            self.transition_to(WorkerState::Dead);
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    Err(_) => {
                        self.transition_to(WorkerState::Dead);
                        return;
                    }
                }
            }
        }

        #[cfg(windows)]
        {
            let _ = self.process.kill();
            let _ = self.process.wait();
            self.transition_to(WorkerState::Dead);
        }
    }

    /// Send a warmup request to initialize the worker's Jest runtime
    fn ping(&mut self) -> Result<()> {
        let request = WarmupRequest {
            req_type: "warmup".to_string(),
        };

        let stdin = self.process.stdin.as_mut().context("No stdin")?;
        let request_json = serde_json::to_string(&request)?;
        writeln!(stdin, "{}", request_json)?;
        stdin.flush()?;

        // Read pong response
        let stdout = self.process.stdout.as_mut().context("No stdout")?;
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line)?;

        self.transition_to(WorkerState::Idle);
        self.last_activity = Instant::now();
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Whether a run should stop scheduling new test files: `bail` is the number of
/// failed test suites to stop after, 0 means never stop early.
pub(crate) fn bail_reached(bail: u32, failed_suites: u32) -> bool {
    bail > 0 && failed_suites >= bail
}

/// Pool of worker processes with parallel execution support
pub struct WorkerPool {
    /// Workers wrapped in `Arc<Mutex>` for thread-safe access
    workers: Vec<Arc<Mutex<Worker>>>,
    /// Maximum number of workers allowed (for defensive bounds checking)
    max_workers: usize,
    worker_script: PathBuf,
}

/// Warmup request to pre-initialize workers
#[derive(Debug, Serialize)]
struct WarmupRequest {
    #[serde(rename = "type")]
    req_type: String,
}

impl WorkerPool {
    pub fn limit(requested: usize) -> usize {
        requested.min(get_max_workers_from_env()).clamp(1, 16)
    }

    /// Create a new worker pool (workers are pre-spawned and warmed up)
    pub fn new(max_workers: usize, worker_script: PathBuf) -> Result<Self> {
        let effective_workers = Self::limit(max_workers);
        info!(
            "Creating worker pool with {} workers (requested: {}, env limit: {})",
            effective_workers,
            max_workers,
            get_max_workers_from_env()
        );

        let mut workers = Vec::with_capacity(effective_workers);

        // Pre-spawn workers
        for id in 0..effective_workers {
            match Worker::spawn(&worker_script, id as u32) {
                Ok(worker) => workers.push(Arc::new(Mutex::new(worker))),
                Err(e) => warn!("Failed to spawn worker: {}", e),
            }
        }

        anyhow::ensure!(!workers.is_empty(), "No Node workers could be started");
        info!("Spawned {} workers", workers.len());

        let pool = Self {
            workers,
            max_workers: effective_workers,
            worker_script,
        };

        // Warm up all workers in parallel
        pool.warmup_workers();

        Ok(pool)
    }

    /// Send ping to all workers to warm them up
    fn warmup_workers(&self) {
        use std::thread;

        let handles: Vec<_> = self
            .workers
            .iter()
            .map(|worker_arc| {
                let worker = Arc::clone(worker_arc);
                thread::spawn(move || {
                    if let Ok(mut w) = worker.lock() {
                        let _ = w.ping();
                    }
                })
            })
            .collect();

        for handle in handles {
            if let Err(e) = handle.join() {
                warn!("Worker warmup thread panicked: {:?}", e);
            }
        }

        debug!("All workers warmed up");
    }

    /// Remove idle workers to free memory
    pub fn cleanup_idle_workers(&mut self) {
        let initial_count = self.workers.len();

        // Keep at least 1 worker, remove idle ones
        self.workers.retain(|worker_arc| {
            if let Ok(worker) = worker_arc.lock() {
                // Keep if not idle or if it's the last worker
                !worker.is_idle()
            } else {
                false // Remove if can't lock (shouldn't happen)
            }
        });

        // Ensure at least 1 worker remains (but don't exceed max_workers)
        if self.workers.is_empty() && initial_count > 0 && self.workers.len() < self.max_workers {
            if let Ok(worker) = Worker::spawn(&self.worker_script, 0) {
                self.workers.push(Arc::new(Mutex::new(worker)));
            }
        }

        let removed = initial_count.saturating_sub(self.workers.len());
        if removed > 0 {
            info!(
                "Cleaned up {} idle workers, {} remaining (max: {})",
                removed,
                self.workers.len(),
                self.max_workers
            );
        }
    }

    /// Get current number of workers
    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    /// Get maximum number of workers allowed
    pub fn max_workers(&self) -> usize {
        self.max_workers
    }

    /// Run a single test file (for compatibility)
    pub fn run_test(
        &mut self,
        transform: &TransformResult,
        config: &WorkerConfig,
        transformer: &Transformer,
    ) -> Result<TestFileResult> {
        debug!(
            "Running test {} in worker",
            transform.original_path.display()
        );

        // Use the first available worker
        if let Some(worker_arc) = self.workers.first() {
            let mut worker = worker_arc
                .lock()
                .map_err(|e| anyhow::anyhow!("Worker lock poisoned: {}", e))?;
            worker.run_test(transform, config, transformer)
        } else {
            anyhow::bail!("No workers available")
        }
    }

    /// Run multiple test files in parallel across all workers
    ///
    /// Returns one entry per transform, in order. With `bail` greater than 0, no
    /// new test file is started once `bail` files have failed (files that are
    /// already running finish); files that were never started are `None`.
    pub fn run_tests(
        &mut self,
        transforms: &[TransformResult],
        config: &WorkerConfig,
        bail: u32,
        transformer: &Transformer,
    ) -> Vec<Option<Result<TestFileResult>>> {
        if transforms.is_empty() {
            return vec![];
        }

        let num_tests = transforms.len();
        // Only use as many workers as we have tests to ensure consistent warmup
        let num_workers = self
            .workers
            .len()
            .min(num_tests)
            .min(config.worker_limit)
            .max(1);
        let mut failed: u32 = 0;
        let mut should_stop = |result: &Result<TestFileResult>| {
            if !matches!(result, Ok(r) if r.passed) {
                failed += 1;
            }
            bail_reached(bail, failed)
        };

        // For small number of tests, just run sequentially to avoid thread overhead
        if num_tests <= 1 || num_workers <= 1 {
            let mut results = Vec::with_capacity(num_tests);
            let mut stopped = false;
            for transform in transforms {
                if stopped {
                    results.push(None);
                    continue;
                }
                let result = self.run_test(transform, config, transformer);
                stopped = should_stop(&result);
                results.push(Some(result));
            }
            return results;
        }

        info!(
            "Running {} tests in parallel across {} workers",
            num_tests, num_workers
        );

        let workers = &self.workers[..num_workers];
        scheduler::run_jobs(
            transforms.iter().collect(),
            num_workers,
            |worker_index, transform: &TransformResult| match workers[worker_index].lock() {
                Ok(mut worker) => worker.run_test(transform, config, transformer),
                Err(e) => Err(anyhow::anyhow!("Worker lock poisoned: {}", e)),
            },
            || {
                warn!("Worker thread panicked");
                Err(anyhow::anyhow!("Worker thread panicked"))
            },
            &mut should_stop,
        )
    }

    /// Shutdown all workers
    pub fn shutdown(&mut self) {
        info!("Shutting down worker pool");
        for worker_arc in &self.workers {
            if let Ok(mut worker) = worker_arc.lock() {
                worker.kill();
            }
        }
        self.workers.clear();
    }

    /// Get health status of all workers
    pub fn health(&self) -> Vec<WorkerHealth> {
        self.workers
            .iter()
            .filter_map(|worker_arc| {
                match worker_arc.lock() {
                    Ok(mut worker) => {
                        let _ = worker.is_alive(); // Update state if process died
                        Some(WorkerHealth {
                            id: worker.id,
                            state: worker.state,
                            tests_run: worker.tests_run,
                            idle_secs: worker.last_activity.elapsed().as_secs(),
                        })
                    }
                    Err(_) => None,
                }
            })
            .collect()
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Find the worker script bundled with jestd
pub fn find_worker_script() -> Result<PathBuf> {
    let script =
        if std::env::var_os("RJEST_NATIVE_WORKER").as_deref() == Some(std::ffi::OsStr::new("1")) {
            "native-worker.cjs"
        } else {
            "worker.js"
        };
    // Check relative to executable
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let candidates = [
                exe_dir.join("../lib/rjest-runtime/src").join(script),
                exe_dir.join("../../crates/rjest-runtime/src").join(script),
                exe_dir.join(script),
            ];

            for candidate in candidates {
                if candidate.exists() {
                    return Ok(candidate.canonicalize()?);
                }
            }
        }
    }

    // Fallback for development
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let dev_path = PathBuf::from(manifest_dir)
        .join("../rjest-runtime/src")
        .join(script);
    if dev_path.exists() {
        return Ok(dev_path.canonicalize()?);
    }

    anyhow::bail!("Could not find worker script")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bail_zero_never_stops() {
        assert!(!bail_reached(0, 0));
        assert!(!bail_reached(0, 100));
    }

    #[test]
    fn bail_stops_once_n_suites_have_failed() {
        assert!(!bail_reached(1, 0));
        assert!(bail_reached(1, 1));
        assert!(!bail_reached(3, 2));
        assert!(bail_reached(3, 3));
        assert!(bail_reached(3, 4));
    }

    #[test]
    fn test_worker_config_default_values() {
        let config = WorkerConfig {
            root_dir: PathBuf::from("/test"),
            ci: false,
            worker_limit: 1,
            coverage_dir: None,
            module_name_mapper: Default::default(),
            transform: Default::default(),
            setup_files: vec![],
            setup_files_after_env: vec![],
            test_timeout: 5000,
            clear_mocks: false,
            reset_mocks: false,
            restore_mocks: false,
            update_snapshots: false,
            test_name_pattern: None,
        };

        assert_eq!(config.test_timeout, 5000);
        assert!(!config.clear_mocks);
        assert!(!config.update_snapshots);
    }

    #[test]
    fn test_test_result_creation() {
        let result = TestResult {
            name: "test example".to_string(),
            status: "passed".to_string(),
            duration_ms: 100,
            error: None,
        };

        assert_eq!(result.name, "test example");
        assert_eq!(result.status, "passed");
        assert_eq!(result.duration_ms, 100);
        assert!(result.error.is_none());
    }

    #[test]
    fn test_test_file_result_creation() {
        let result = TestFileResult {
            path: "test/example.test.ts".to_string(),
            passed: true,
            duration_ms: 500,
            tests: vec![],
            snapshot_summary: None,
        };

        assert!(result.passed);
        assert_eq!(result.duration_ms, 500);
        assert!(result.tests.is_empty());
        assert!(result.snapshot_summary.is_none());
    }

    #[test]
    fn test_snapshot_summary_default() {
        let summary = SnapshotSummary::default();
        assert_eq!(summary.added, 0);
        assert_eq!(summary.updated, 0);
        assert_eq!(summary.matched, 0);
        assert_eq!(summary.unmatched, 0);
    }

    #[test]
    fn test_snapshot_summary_with_values() {
        let summary = SnapshotSummary {
            added: 2,
            updated: 1,
            matched: 5,
            unmatched: 1,
        };

        assert_eq!(summary.added, 2);
        assert_eq!(summary.updated, 1);
        assert_eq!(summary.matched, 5);
        assert_eq!(summary.unmatched, 1);
    }

    #[test]
    fn test_test_error_creation() {
        let error = TestError {
            message: "Expected 1 to equal 2".to_string(),
            stack: Some("at test (test/example.test.ts:10:5)".to_string()),
            diff: Some("  - Expected\n  + Received\n\n  1\n  2".to_string()),
        };

        assert!(error.message.contains("Expected"));
        assert!(error.stack.is_some());
        assert!(error.diff.is_some());
    }

    #[test]
    fn test_worker_config_with_test_pattern() {
        let config = WorkerConfig {
            root_dir: PathBuf::from("/test"),
            ci: false,
            worker_limit: 1,
            coverage_dir: None,
            module_name_mapper: Default::default(),
            transform: Default::default(),
            setup_files: vec![],
            setup_files_after_env: vec![],
            test_timeout: 5000,
            clear_mocks: false,
            reset_mocks: false,
            restore_mocks: false,
            update_snapshots: false,
            test_name_pattern: Some("skip.*".to_string()),
        };

        assert_eq!(config.test_name_pattern, Some("skip.*".to_string()));
    }
}
