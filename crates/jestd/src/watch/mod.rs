use anyhow::{Context, Result};
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{debug, info};

/// File watcher for watch mode
pub struct FileWatcher {
    watcher: RecommendedWatcher,
    rx: Receiver<Result<Event, notify::Error>>,
    watched_paths: Arc<Mutex<HashSet<PathBuf>>>,
}

impl FileWatcher {
    pub fn new() -> Result<Self> {
        let (tx, rx) = channel();

        let watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if matches!(&res, Ok(e) if matches!(e.kind, notify::EventKind::Access(_))) {
                    return;
                }
                let _ = tx.send(res);
            },
            Config::default().with_poll_interval(Duration::from_millis(500)),
        )?;

        Ok(Self {
            watcher,
            rx,
            watched_paths: Arc::new(Mutex::new(HashSet::new())),
        })
    }

    /// Watch a directory recursively
    pub fn watch(&mut self, path: &Path) -> Result<()> {
        let path = path
            .canonicalize()
            .with_context(|| format!("Failed to canonicalize path: {}", path.display()))?;
        let mut watched = match self.watched_paths.lock() {
            Ok(watched) => watched,
            Err(e) => {
                return Err(anyhow::anyhow!(
                    "Failed to lock watched_paths for watching: {}",
                    e
                ));
            }
        };

        if !watched.contains(&path) {
            self.watcher
                .watch(&path, RecursiveMode::Recursive)
                .with_context(|| format!("Failed to watch path: {}", path.display()))?;
            watched.insert(path.clone());
            info!("Watching {}", path.display());
        }

        Ok(())
    }

    /// Stop watching a directory
    pub fn unwatch(&mut self, path: &Path) -> Result<()> {
        let path = path
            .canonicalize()
            .with_context(|| format!("Failed to canonicalize path: {}", path.display()))?;
        let mut watched = match self.watched_paths.lock() {
            Ok(watched) => watched,
            Err(e) => {
                return Err(anyhow::anyhow!(
                    "Failed to lock watched_paths for unwatching: {}",
                    e
                ));
            }
        };

        if watched.remove(&path) {
            self.watcher
                .unwatch(&path)
                .with_context(|| format!("Failed to unwatch path: {}", path.display()))?;
            info!("Stopped watching {}", path.display());
        }

        Ok(())
    }

    /// Get pending file change events (non-blocking)
    pub fn get_changes(&self) -> Vec<PathBuf> {
        let mut changed_files = HashSet::new();

        // Drain all pending events
        while let Ok(event) = self.rx.try_recv() {
            if let Ok(event) = event {
                for path in event.paths {
                    // Only include source files
                    if is_source_file(&path) {
                        debug!("File changed: {}", path.display());
                        changed_files.insert(path);
                    }
                }
            }
        }

        changed_files.into_iter().collect()
    }

    /// Wait for file changes with timeout (blocking)
    pub fn wait_for_changes(&self, timeout: Duration) -> Vec<PathBuf> {
        let mut changed_files = HashSet::new();

        // Wait for first event with timeout
        match self.rx.recv_timeout(timeout) {
            Ok(Ok(event)) => {
                for path in event.paths {
                    if is_source_file(&path) {
                        changed_files.insert(path);
                    }
                }
            }
            _ => return vec![],
        }

        // Drain any additional events that came in (debounce)
        std::thread::sleep(Duration::from_millis(50));
        while let Ok(Ok(event)) = self.rx.try_recv() {
            for path in event.paths {
                if is_source_file(&path) {
                    changed_files.insert(path);
                }
            }
        }

        changed_files.into_iter().collect()
    }
}

fn is_source_file(path: &Path) -> bool {
    if path.components().any(|c| {
        matches!(
            c.as_os_str().to_str(),
            Some("node_modules" | ".git" | ".rjest")
        )
    }) {
        return false;
    }
    if let Some(ext) = path.extension() {
        let ext = ext.to_string_lossy();
        matches!(
            ext.as_ref(),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "json" | "md"
        )
    } else {
        false
    }
}
