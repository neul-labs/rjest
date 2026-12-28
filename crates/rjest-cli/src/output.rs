use anyhow::Result;
use rjest_protocol::{RunResponse, TestFileResult, TestResult, TestStatus};
use std::io::IsTerminal;

use crate::args::Args;

/// Render test results to stdout
pub fn render(response: &RunResponse, args: &Args) -> Result<()> {
    if args.json || args.machine {
        render_json(response)?;
    } else {
        let style = Style::for_args(args, std::io::stdout().is_terminal());
        render_human(response, args.verbose, style)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
struct Style {
    enabled: bool,
}

impl Style {
    fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    fn for_args(args: &Args, is_tty: bool) -> Self {
        let no_color_env = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let enabled = if args.no_colors {
            false
        } else if args.colors {
            true
        } else {
            is_tty && !no_color_env
        };
        Self::new(enabled)
    }

    fn paint(&self, code: &str, text: impl AsRef<str>) -> String {
        if self.enabled {
            format!("\x1b[{}m{}\x1b[0m", code, text.as_ref())
        } else {
            text.as_ref().to_string()
        }
    }

    fn green(&self, text: impl AsRef<str>) -> String {
        self.paint("32", text)
    }

    fn red(&self, text: impl AsRef<str>) -> String {
        self.paint("31", text)
    }

    fn yellow(&self, text: impl AsRef<str>) -> String {
        self.paint("33", text)
    }

    fn magenta(&self, text: impl AsRef<str>) -> String {
        self.paint("35", text)
    }
}

fn render_json(response: &RunResponse) -> Result<()> {
    let json = serde_json::to_string_pretty(response)?;
    println!("{}", json);
    Ok(())
}

fn render_human(response: &RunResponse, verbose: bool, style: Style) -> Result<()> {
    // Print per-file results
    for file_result in &response.test_results {
        print_file_result(file_result, verbose, style);
    }

    // Print failures in detail
    let failures: Vec<_> = response
        .test_results
        .iter()
        .flat_map(|f| {
            f.tests
                .iter()
                .filter(|t| t.status == TestStatus::Failed)
                .map(move |t| (&f.path, t))
        })
        .collect();

    if !failures.is_empty() {
        println!();
        println!("Failures:");
        println!();
        for (path, test) in &failures {
            print_failure(path, test, style);
        }
    }

    // Print summary
    println!();
    print_summary(response, style);

    // GitHub Actions annotations for failed tests
    if std::env::var("GITHUB_ACTIONS")
        .map(|v| v == "true")
        .unwrap_or(false)
    {
        for (path, test) in &failures {
            println!("{}", github_annotation(path, test));
        }
    }

    Ok(())
}

fn escape_annotation(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn github_annotation(path: &str, test: &TestResult) -> String {
    let mut properties = format!("file={}", display_path(path));
    if let Some(location) = test.error.as_ref().and_then(|e| e.location.as_ref()) {
        properties.push_str(&format!(",line={}", location.line));
    }
    properties.push_str(&format!(",title={}", escape_annotation(&test.name)));
    let message = test
        .error
        .as_ref()
        .map(|e| e.message.as_str())
        .unwrap_or("Test failed");
    format!("::error {}::{}", properties, escape_annotation(message))
}

/// Show a path relative to the current working directory when possible.
fn display_path(path: &str) -> String {
    if let Ok(cwd) = std::env::current_dir() {
        if let Ok(relative) = std::path::Path::new(path).strip_prefix(&cwd) {
            return relative.display().to_string();
        }
    }
    path.to_string()
}

fn print_file_result(result: &TestFileResult, verbose: bool, style: Style) {
    let status = if result.passed {
        style.green(" PASS ")
    } else {
        style.red(" FAIL ")
    };

    println!("{} {}", status, result.path);

    if verbose {
        for test in &result.tests {
            let text = match test.status {
                TestStatus::Passed => style.green(format!("✓ {}", test.name)),
                TestStatus::Failed => style.red(format!("✕ {}", test.name)),
                TestStatus::Skipped => style.yellow(format!("○ {}", test.name)),
                TestStatus::Todo => style.magenta(format!("✎ {}", test.name)),
            };
            println!("  {} ({} ms)", text, test.duration_ms);
        }
    }
}

fn print_failure(path: &str, test: &TestResult, style: Style) {
    println!("  {}", style.red(format!("● {} > {}", path, test.name)));
    println!();

    if let Some(ref error) = test.error {
        // Print error message
        for line in error.message.lines() {
            println!("    {}", line);
        }
        println!();

        // Print diff if available
        if let Some(ref diff) = error.diff {
            for line in diff.lines() {
                let colored = if line.starts_with('+') {
                    style.green(line)
                } else if line.starts_with('-') {
                    style.red(line)
                } else {
                    line.to_string()
                };
                println!("    {}", colored);
            }
            println!();
        }

        // Print stack trace location
        if let Some(ref location) = error.location {
            println!("      at {}:{}", location.file, location.line);
            println!();
        }
    }
}

fn print_summary(response: &RunResponse, style: Style) {
    let suites_status = if response.num_failed_suites > 0 {
        format!(
            "{}, {} passed",
            style.red(format!("{} failed", response.num_failed_suites)),
            response.num_passed_suites
        )
    } else {
        style.green(format!("{} passed", response.num_passed_suites))
    };

    let tests_status = if response.num_failed_tests > 0 {
        format!(
            "{}, {} passed",
            style.red(format!("{} failed", response.num_failed_tests)),
            response.num_passed_tests
        )
    } else {
        style.green(format!("{} passed", response.num_passed_tests))
    };

    let total_tests = response.num_passed_tests
        + response.num_failed_tests
        + response.num_skipped_tests
        + response.num_todo_tests;

    println!(
        "Test Suites: {}, {}",
        suites_status,
        suites_total_label(response)
    );
    println!("Tests:       {}, {} total", tests_status, total_tests);

    if response.num_skipped_tests > 0 {
        println!("Skipped:     {}", response.num_skipped_tests);
    }
    if response.num_todo_tests > 0 {
        println!("Todo:        {}", response.num_todo_tests);
    }

    // Print snapshot summary if present
    if let Some(ref snap) = response.snapshot_summary {
        let mut parts = vec![];
        if snap.matched > 0 {
            parts.push(format!("{} passed", snap.matched));
        }
        if snap.added > 0 {
            parts.push(format!("{} added", snap.added));
        }
        if snap.updated > 0 {
            parts.push(format!("{} updated", snap.updated));
        }
        if snap.unmatched > 0 {
            parts.push(style.red(format!("{} failed", snap.unmatched)));
        }
        if !parts.is_empty() {
            println!("Snapshots:   {}", parts.join(", "));
        }
    }

    // Print timing
    let duration_secs = response.duration_ms as f64 / 1000.0;
    println!("Time:        {:.3} s", duration_secs);

    if let Some(notice) = bail_notice(response) {
        println!("{}", style.red(notice));
    }
}

/// "N total", or "N of M total" when some test files were not run (as Jest prints it)
fn suites_total_label(response: &RunResponse) -> String {
    let run = response.num_passed_suites + response.num_failed_suites;
    if response.num_not_run_suites > 0 {
        format!("{} of {} total", run, run + response.num_not_run_suites)
    } else {
        format!("{} total", run)
    }
}

/// Line telling the user the run stopped early because of `bail`
fn bail_notice(response: &RunResponse) -> Option<String> {
    if !response.bailed {
        return None;
    }
    let failed = format!(
        "Test run stopped early (bail): {} failed test suite{}",
        response.num_failed_suites,
        if response.num_failed_suites == 1 {
            ""
        } else {
            "s"
        },
    );
    let not_run = response.num_not_run_suites;
    Some(match not_run {
        0 => format!("{}.", failed),
        1 => format!("{}, 1 test file was not run.", failed),
        n => format!("{}, {} test files were not run.", failed, n),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn response(failed: u32, passed: u32, not_run: u32, bailed: bool) -> RunResponse {
        RunResponse {
            success: failed == 0,
            num_passed_suites: passed,
            num_failed_suites: failed,
            num_passed_tests: 0,
            num_failed_tests: 0,
            num_skipped_tests: 0,
            num_todo_tests: 0,
            duration_ms: 0,
            test_results: vec![],
            snapshot_summary: None,
            bailed,
            num_not_run_suites: not_run,
        }
    }

    #[test]
    fn style_respects_flags_and_no_color() {
        let mut args = Args::parse_from(["jest"]);
        assert!(Style::for_args(&args, true).enabled);
        assert!(!Style::for_args(&args, false).enabled);
        args.colors = true;
        assert!(Style::for_args(&args, false).enabled);
        args.colors = false;
        args.no_colors = true;
        assert!(!Style::for_args(&args, true).enabled);
    }

    #[test]
    fn plain_style_has_no_escape_codes() {
        let style = Style::new(false);
        assert_eq!(style.green("PASS"), "PASS");
        assert_eq!(style.red("FAIL"), "FAIL");
        assert!(!style.yellow("x").contains("\x1b["));
    }

    #[test]
    fn colored_style_wraps_escapes() {
        assert_eq!(Style::new(true).green("PASS"), "\x1b[32mPASS\x1b[0m");
    }

    #[test]
    fn summary_counts_files_that_were_not_run() {
        assert_eq!(suites_total_label(&response(1, 2, 0, false)), "3 total");
        assert_eq!(suites_total_label(&response(1, 1, 3, true)), "2 of 5 total");
    }

    #[test]
    fn github_annotations_escape_and_use_first_line() {
        let test = TestResult {
            name: "adds 100%\nof it".to_string(),
            status: TestStatus::Failed,
            duration_ms: 0,
            error: Some(rjest_protocol::TestError {
                message: "first line\nsecond line".to_string(),
                stack: None,
                diff: None,
                location: Some(rjest_protocol::SourceLocation {
                    file: "src/math.test.ts".to_string(),
                    line: 12,
                    column: Some(1),
                }),
            }),
        };
        let line = github_annotation("src/math.test.ts", &test);
        assert_eq!(
            line,
            "::error file=src/math.test.ts,line=12,title=adds 100%25%0Aof it::first line%0Asecond line"
        );
    }

    #[test]
    fn summary_says_the_run_stopped_early() {
        assert_eq!(bail_notice(&response(1, 0, 0, false)), None);
        assert_eq!(
            bail_notice(&response(1, 0, 3, true)).unwrap(),
            "Test run stopped early (bail): 1 failed test suite, 3 test files were not run."
        );
        assert_eq!(
            bail_notice(&response(2, 4, 1, true)).unwrap(),
            "Test run stopped early (bail): 2 failed test suites, 1 test file was not run."
        );
        // Multi-project runs stop before later projects, whose files are not counted
        assert_eq!(
            bail_notice(&response(1, 0, 0, true)).unwrap(),
            "Test run stopped early (bail): 1 failed test suite."
        );
    }
}
