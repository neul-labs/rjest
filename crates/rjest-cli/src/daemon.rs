use anyhow::{Context, Result};
use rjest_protocol::{socket_path, Request, Response, WorkerState};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::client;

const MAX_START_ATTEMPTS: u32 = 50;
const START_POLL_INTERVAL_MS: u64 = 100;
const MAX_STOP_ATTEMPTS: u32 = 30;
const STOP_POLL_INTERVAL_MS: u64 = 100;

/// Daemon manager lifecycle states
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DaemonManagerState {
    Checking,
    Starting { attempt: u32 },
    Stopping { attempt: u32 },
}

/// Ensure the daemon is running, starting it if necessary
pub fn ensure_running() -> Result<()> {
    let mut state = DaemonManagerState::Checking;

    loop {
        state = match state {
            DaemonManagerState::Checking => {
                if let Some(info) = client::ping_info()? {
                    if version_matches(&info) {
                        return Ok(());
                    }
                    eprintln!(
                        "Restarting rjest daemon ({} -> {})",
                        info.version,
                        env!("CARGO_PKG_VERSION")
                    );
                    stop().ok();
                    start()?;
                    DaemonManagerState::Starting { attempt: 1 }
                } else if client::ping()? {
                    // An old daemon that answers with a bare Pong: restart it.
                    eprintln!("Restarting rjest daemon (unknown older version)");
                    stop().ok();
                    start()?;
                    DaemonManagerState::Starting { attempt: 1 }
                } else {
                    eprintln!("Starting rjest daemon...");
                    start()?;
                    DaemonManagerState::Starting { attempt: 1 }
                }
            }
            DaemonManagerState::Starting { attempt } => {
                if attempt > MAX_START_ATTEMPTS {
                    anyhow::bail!("Daemon failed to start within timeout")
                }
                thread::sleep(Duration::from_millis(START_POLL_INTERVAL_MS));
                if client::ping()? {
                    return Ok(());
                }
                DaemonManagerState::Starting {
                    attempt: attempt + 1,
                }
            }
            // Terminal states that shouldn't be reached in this flow
            DaemonManagerState::Stopping { .. } => {
                return Ok(());
            }
        };
    }
}

fn version_matches(info: &rjest_protocol::PongInfo) -> bool {
    info.protocol == rjest_protocol::PROTOCOL_VERSION
        && info.version == env!("CARGO_PKG_VERSION")
}

/// Start the daemon as a background process
fn start() -> Result<()> {
    // Find the jestd binary - it should be alongside this binary
    let current_exe = std::env::current_exe()?;
    let bin_dir = current_exe.parent().context("No parent directory")?;
    let jestd_path = bin_dir.join("jestd");

    if !jestd_path.exists() {
        anyhow::bail!(
            "jestd daemon not found at {}. Please ensure it's installed.",
            jestd_path.display()
        );
    }

    // Spawn daemon in background
    Command::new(&jestd_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Failed to spawn daemon")?;

    Ok(())
}

/// Get daemon status
pub fn status() -> Result<()> {
    if !client::ping()? {
        println!("Daemon is not running");
        return Ok(());
    }

    let response = client::send_request(Request::Status)?;

    match response {
        Response::Status(status) => {
            println!("rjest daemon v{}", status.version);
            println!("Uptime: {}s", status.uptime_secs);
            println!("Projects tracked: {}", status.projects_count);
            println!();
            println!("Cache:");
            println!(
                "  Transforms: {} ({} bytes)",
                status.cache_stats.transform_count, status.cache_stats.transform_size_bytes
            );
            println!("  Graphs: {}", status.cache_stats.graph_count);
            println!("  Hit rate: {:.1}%", status.cache_stats.hit_rate * 100.0);
            println!();
            println!("Workers:");
            println!("  Active: {}", status.worker_stats.active);
            println!("  Idle: {}", status.worker_stats.idle);
            println!("  Total tests run: {}", status.worker_stats.total_tests_run);
        }
        Response::Error(err) => {
            eprintln!("Error getting status: {}", err.message);
        }
        _ => {
            eprintln!("Unexpected response");
        }
    }

    Ok(())
}

/// Stop the daemon
pub fn stop() -> Result<()> {
    let mut state = DaemonManagerState::Checking;

    loop {
        state = match state {
            DaemonManagerState::Checking => {
                if !client::ping()? {
                    println!("Daemon is not running");
                    return Ok(());
                }

                let response = client::send_request(Request::Shutdown)?;
                match response {
                    Response::ShuttingDown => {
                        println!("Daemon stopping...");
                        DaemonManagerState::Stopping { attempt: 1 }
                    }
                    Response::Error(err) => {
                        eprintln!("Error stopping daemon: {}", err.message);
                        return Ok(());
                    }
                    _ => {
                        eprintln!("Unexpected response");
                        return Ok(());
                    }
                }
            }
            DaemonManagerState::Stopping { attempt } => {
                if attempt > MAX_STOP_ATTEMPTS {
                    // Force remove socket if daemon didn't clean up
                    let sock = socket_path();
                    if sock.exists() {
                        std::fs::remove_file(&sock).ok();
                    }
                    println!("Daemon stopped (forced)");
                    return Ok(());
                }

                thread::sleep(Duration::from_millis(STOP_POLL_INTERVAL_MS));
                let sock = socket_path();
                if !sock.exists() {
                    println!("Daemon stopped");
                    return Ok(());
                }
                DaemonManagerState::Stopping {
                    attempt: attempt + 1,
                }
            }
            // Terminal states that shouldn't be reached in this flow
            DaemonManagerState::Starting { .. } => {
                return Ok(());
            }
        };
    }
}

/// Health check - detailed diagnostics
pub fn health() -> Result<()> {
    if !client::ping()? {
        println!("Health: \x1b[31mUNHEALTHY\x1b[0m");
        println!("Status: Daemon is not running");
        std::process::exit(1);
    }

    let response = client::send_request(Request::Health)?;

    match response {
        Response::Health(health) => {
            // Health status
            if health.healthy {
                println!("Health: \x1b[32mHEALTHY\x1b[0m");
            } else {
                println!("Health: \x1b[31mUNHEALTHY\x1b[0m");
            }

            println!();
            println!("Version:         {}", health.version);
            println!("Uptime:          {}s", health.uptime_secs);
            println!("Response time:   {} us", health.latency_us);
            println!("Memory:          {} KB", health.memory_bytes / 1024);
            println!();
            println!("Resources:");
            println!("  Cached projects:  {}", health.cached_projects);
            println!("  Watch sessions:   {}", health.watch_sessions);

            if !health.workers.is_empty() {
                println!();
                println!("Workers:");
                for worker in &health.workers {
                    let status = match worker.state {
                        WorkerState::Dead => "\x1b[31mDEAD\x1b[0m",
                        WorkerState::Running => "\x1b[33mBUSY\x1b[0m",
                        WorkerState::Terminating => "\x1b[33mSTOPPING\x1b[0m",
                        WorkerState::Spawning | WorkerState::WarmingUp => "\x1b[36mWARMING\x1b[0m",
                        WorkerState::Idle | WorkerState::Recycling => "\x1b[32mIDLE\x1b[0m",
                    };
                    println!(
                        "  Worker {}: {} - {} tests run, idle {}s",
                        worker.id, status, worker.tests_run, worker.idle_secs
                    );
                }
            }

            if !health.issues.is_empty() {
                println!();
                println!("\x1b[31mIssues:\x1b[0m");
                for issue in &health.issues {
                    println!("  - {}", issue);
                }
            }

            if !health.healthy {
                std::process::exit(1);
            }
        }
        Response::Error(err) => {
            eprintln!("Error getting health: {}", err.message);
            std::process::exit(1);
        }
        _ => {
            eprintln!("Unexpected response");
            std::process::exit(1);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_requires_the_same_version_and_protocol() {
        let same = rjest_protocol::PongInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            protocol: rjest_protocol::PROTOCOL_VERSION,
        };
        assert!(version_matches(&same));

        let old_version = rjest_protocol::PongInfo {
            version: "0.0.1".to_string(),
            protocol: rjest_protocol::PROTOCOL_VERSION,
        };
        assert!(!version_matches(&old_version));

        let old_protocol = rjest_protocol::PongInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            protocol: rjest_protocol::PROTOCOL_VERSION + 1,
        };
        assert!(!version_matches(&old_protocol));
    }
}
