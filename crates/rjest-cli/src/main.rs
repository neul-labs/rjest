use anyhow::{Context, Result};

mod args;
mod client;
mod daemon;
mod output;

use args::Args;
use clap::Parser;

fn main() -> Result<()> {
    let args = Args::parse();

    // Handle daemon management commands
    if args.daemon_status {
        return daemon::status();
    }
    if args.daemon_stop {
        return daemon::stop();
    }
    if args.daemon_restart {
        daemon::stop().ok();
        return run_tests(args);
    }
    if args.daemon_health {
        return daemon::health();
    }

    // Handle fallback to upstream Jest
    if args.fallback_to_jest || fallback_requested(std::env::var("RJEST_FALLBACK").ok().as_deref())
    {
        return fallback::run_upstream_jest(&args);
    }

    run_tests(args)
}

/// Whether the value of `RJEST_FALLBACK` asks for upstream Jest
fn fallback_requested(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        ["1", "true", "yes"]
            .iter()
            .any(|on| value.eq_ignore_ascii_case(on))
    })
}

fn daemon_coverage_warning(args: &Args) -> Option<&'static str> {
    args.coverage.then_some(
        "warning: --coverage is not supported by the rjest daemon yet. Rerun with --fallback-to-jest to collect coverage.",
    )
}

fn run_tests(args: Args) -> Result<()> {
    if args.list_tests {
        daemon::ensure_running()?;
        let request = args.to_run_request()?;
        let response = client::send_request(rjest_protocol::Request::ListTests(request))?;
        match response {
            rjest_protocol::Response::ListTests(files) => {
                if args.json {
                    println!("{}", serde_json::to_string_pretty(&files)?);
                } else {
                    for file in files {
                        println!("{file}");
                    }
                }
                return Ok(());
            }
            rjest_protocol::Response::Error(err) => {
                eprintln!("Error listing tests: {}", err.message);
                std::process::exit(1);
            }
            _ => anyhow::bail!("Unexpected response to --listTests"),
        }
    }

    if let Some(warning) = daemon_coverage_warning(&args) {
        eprintln!("{warning}");
    }

    // Ensure daemon is running
    daemon::ensure_running()?;

    // Handle watch mode
    if args.watch || args.watch_all {
        return run_watch_mode(args);
    }

    // Build request from args
    let request = args.to_run_request()?;

    // Send to daemon and get response
    let response = client::send_request(rjest_protocol::Request::Run(request))?;

    // Render output
    match response {
        rjest_protocol::Response::Run(run_response) => {
            output::render(&run_response, &args)?;
            if let Some(message) = no_tests_message(&run_response, &args) {
                eprintln!("{message}");
            }
            if run_response.success {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
        rjest_protocol::Response::Error(err) => {
            anyhow::bail!("{}: {}", err.code as u8, err.message);
        }
        _ => {
            anyhow::bail!("Unexpected response from daemon");
        }
    }
}

/// Jest's message for a run that matched no test files, or None if tests ran.
fn no_tests_message(response: &rjest_protocol::RunResponse, args: &Args) -> Option<String> {
    let suites = response.num_passed_suites + response.num_failed_suites;
    if suites > 0 || !response.test_results.is_empty() {
        return None;
    }
    Some(if response.success {
        if args.only_changed && !args.pass_with_no_tests {
            "No tests found related to files changed since last commit.".to_string()
        } else {
            "No tests found, exiting with code 0".to_string()
        }
    } else {
        "No tests found, exiting with code 1\nRun with `--passWithNoTests` to exit with code 0"
            .to_string()
    })
}

fn run_watch_mode(args: Args) -> Result<()> {
    use rjest_protocol::{
        Request, Response, WatchPollRequest, WatchStartRequest, WatchStopRequest,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Set up Ctrl+C handler
    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    ctrlc::set_handler(move || {
        eprintln!("\n\nWatch mode interrupted");
        r.store(false, Ordering::SeqCst);
    })?;

    // Create a pooled client for the watch session (more efficient than creating new socket each poll)
    let mut client = client::Client::new().context("Failed to connect to daemon")?;

    // Build watch start request
    let watch_request = WatchStartRequest {
        project_root: std::env::current_dir()?.to_string_lossy().to_string(),
        patterns: args.patterns.clone(),
        flags: args.to_run_flags(),
    };

    // Start watch session
    eprintln!("\nWatch mode enabled. Press Ctrl+C to exit.\n");
    let response = client.send_request(Request::WatchStart(watch_request))?;

    let session_id = match response {
        Response::WatchStarted(watch_started) => {
            // Render initial results
            output::render(&watch_started.initial_run, &args)?;
            if !watch_started.initial_run.success {
                eprintln!("\nTests failed. Watching for changes...");
            } else {
                eprintln!("\nWatching for changes...");
            }
            watch_started.session_id
        }
        Response::Error(err) => {
            anyhow::bail!("Failed to start watch mode: {}", err.message);
        }
        _ => {
            anyhow::bail!("Unexpected response from daemon");
        }
    };

    // Poll loop - reuses the same connection for better performance
    while running.load(Ordering::SeqCst) {
        let poll_request = WatchPollRequest {
            session_id: session_id.clone(),
            timeout_ms: 1000, // Poll every second
        };

        let response = client.send_request(Request::WatchPoll(poll_request))?;

        if let Response::WatchPoll(poll_response) = response {
            if !poll_response.has_changes {
                continue;
            }
            if !poll_response.changed_files.is_empty() {
                eprintln!("\n\x1b[2m--- File changes detected ---\x1b[0m");
                for file in &poll_response.changed_files {
                    eprintln!("  {}", file);
                }
            }

            if let Some(run_result) = poll_response.run_result {
                eprintln!();
                output::render(&run_result, &args)?;
                if run_result.success {
                    eprintln!("\nWatching for changes...");
                } else {
                    eprintln!("\nTests failed. Watching for changes...");
                }
            }
        } else if let Response::Error(err) = response {
            eprintln!("Watch error: {}", err.message);
        }
    }

    // Stop watch session
    let stop_request = WatchStopRequest {
        session_id: session_id.clone(),
    };
    let _ = client.send_request(Request::WatchStop(stop_request));

    Ok(())
}

mod fallback {
    use super::*;
    use std::process::Command;

    pub fn run_upstream_jest(args: &Args) -> Result<()> {
        eprintln!("rjest: falling back to upstream Jest");

        let mut cmd = Command::new("npx");
        cmd.arg("jest");

        // Forward patterns
        for pattern in &args.patterns {
            cmd.arg(pattern);
        }

        // Forward flags
        if args.run_in_band {
            cmd.arg("--runInBand");
        }
        if args.watch {
            cmd.arg("--watch");
        }
        if args.watch_all {
            cmd.arg("--watchAll");
        }
        if let Some(bail) = args.bail {
            cmd.arg(format!("--bail={}", bail));
        }
        if args.json {
            cmd.arg("--json");
        }
        if args.verbose {
            cmd.arg("--verbose");
        }
        if args.coverage {
            cmd.arg("--coverage");
        }
        if args.update_snapshots {
            cmd.arg("-u");
        }
        if args.only_changed {
            cmd.arg("--onlyChanged");
        }
        if args.pass_with_no_tests {
            cmd.arg("--passWithNoTests");
        }
        if let Some(ref max_workers) = args.max_workers {
            cmd.arg(format!("--maxWorkers={}", max_workers));
        }
        if let Some(ref config) = args.config {
            cmd.arg(format!("--config={}", config));
        }
        if let Some(ref pattern) = args.test_name_pattern {
            cmd.arg(format!("--testNamePattern={}", pattern));
        }
        for file in &args.find_related_tests {
            cmd.arg("--findRelatedTests").arg(file);
        }

        let status = cmd.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rjest_protocol::RunResponse;

    fn empty_response(success: bool) -> RunResponse {
        RunResponse {
            success,
            num_passed_suites: 0,
            num_failed_suites: 0,
            num_passed_tests: 0,
            num_failed_tests: 0,
            num_skipped_tests: 0,
            num_todo_tests: 0,
            duration_ms: 0,
            test_results: vec![],
            snapshot_summary: None,
            bailed: false,
            num_not_run_suites: 0,
        }
    }

    fn args(argv: &[&str]) -> Args {
        Args::try_parse_from(std::iter::once("jest").chain(argv.iter().copied())).unwrap()
    }

    #[test]
    fn fallback_env_needs_a_truthy_value() {
        for value in ["1", "true", "TRUE", "yes", "Yes"] {
            assert!(fallback_requested(Some(value)), "{value:?}");
        }
        for value in ["", "0", "false", "False", "no", "2"] {
            assert!(!fallback_requested(Some(value)), "{value:?}");
        }
        assert!(!fallback_requested(None));
    }

    #[test]
    fn daemon_warns_only_when_coverage_is_requested() {
        assert_eq!(daemon_coverage_warning(&args(&[])), None);
        assert!(daemon_coverage_warning(&args(&["--coverage"])).is_some());
        for mode in ["--json", "--machine", "--watch"] {
            assert_eq!(daemon_coverage_warning(&args(&[mode])), None);
            let warning = daemon_coverage_warning(&args(&["--coverage", mode])).unwrap();
            assert!(warning.contains("--fallback-to-jest"));
        }
    }

    #[test]
    fn no_tests_found_fails_with_jest_message() {
        let msg = no_tests_message(&empty_response(false), &args(&["missing/"])).unwrap();
        assert!(
            msg.starts_with("No tests found, exiting with code 1"),
            "{msg}"
        );
        assert!(msg.contains("--passWithNoTests"), "{msg}");
    }

    #[test]
    fn pass_with_no_tests_reports_code_0() {
        let msg = no_tests_message(&empty_response(true), &args(&["--passWithNoTests"])).unwrap();
        assert_eq!(msg, "No tests found, exiting with code 0");
    }

    #[test]
    fn only_changed_with_nothing_to_run() {
        let msg = no_tests_message(&empty_response(true), &args(&["-o"])).unwrap();
        assert_eq!(
            msg,
            "No tests found related to files changed since last commit."
        );
    }

    #[test]
    fn no_message_when_suites_ran() {
        let mut response = empty_response(true);
        response.num_passed_suites = 1;
        assert!(no_tests_message(&response, &args(&[])).is_none());
    }
}
