use anyhow::Result;
use clap::Parser;
use rjest_protocol::{RunFlags, RunRequest};

fn parse_max_workers(value: &str) -> std::result::Result<u32, String> {
    if let Some(percent) = value.strip_suffix('%') {
        let pct: f64 = percent
            .parse()
            .map_err(|_| format!("invalid maxWorkers percentage: {value}"))?;
        if !(pct > 0.0) {
            return Err(format!(
                "maxWorkers percentage must be greater than 0: {value}"
            ));
        }
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1) as f64;
        return Ok(((cpus * pct / 100.0).ceil() as u32).max(1));
    }
    let workers: u32 = value
        .parse()
        .map_err(|_| format!("invalid maxWorkers value: {value}"))?;
    if workers == 0 {
        return Err("maxWorkers must be at least 1".to_string());
    }
    Ok(workers)
}

#[derive(Parser, Debug)]
#[command(
    name = "jest",
    about = "Fast Jest-compatible test runner powered by rjest",
    version,
    after_help = "For more information, see https://github.com/neul-labs/rjest"
)]
pub struct Args {
    /// Test file patterns to run
    #[arg(num_args = 0..)]
    pub patterns: Vec<String>,

    /// Run all tests serially in the current process
    #[arg(short = 'i', long = "runInBand")]
    pub run_in_band: bool,

    /// Watch files for changes and rerun related tests
    #[arg(long)]
    pub watch: bool,

    /// Watch files for changes and rerun all tests
    #[arg(long = "watchAll")]
    pub watch_all: bool,

    /// Stop running tests after N failed test suites (default 1 when given
    /// without a value). Overrides `bail` in the Jest config; `--bail=0` turns
    /// it off.
    #[arg(
        short,
        long,
        value_name = "N",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "1"
    )]
    pub bail: Option<u32>,

    /// Print test results in JSON format
    #[arg(long)]
    pub json: bool,

    /// Machine-readable output optimized for AI agents
    #[arg(long)]
    pub machine: bool,

    /// Display individual test results
    #[arg(long)]
    pub verbose: bool,

    /// Specifies the maximum number of workers (a number or a percentage)
    #[arg(short = 'w', long = "maxWorkers", value_parser = parse_max_workers)]
    pub max_workers: Option<u32>,

    /// Path to Jest configuration file
    #[arg(short = 'c', long)]
    pub config: Option<String>,

    /// Only run tests related to changed files
    #[arg(short = 'o', long = "onlyChanged")]
    pub only_changed: bool,

    /// Run tests related to specific files
    #[arg(long = "findRelatedTests", num_args = 1..)]
    pub find_related_tests: Vec<String>,

    /// Update snapshots
    #[arg(short = 'u', long = "updateSnapshot")]
    pub update_snapshots: bool,

    /// Collect coverage with --fallback-to-jest (unsupported by the rjest daemon)
    #[arg(long)]
    pub coverage: bool,

    /// Run only tests matching this pattern
    #[arg(short = 't', long = "testNamePattern")]
    pub test_name_pattern: Option<String>,

    /// Exit with code 0 instead of 1 when no test files are found
    #[arg(long = "passWithNoTests")]
    pub pass_with_no_tests: bool,

    /// Force fallback to upstream Jest
    #[arg(long = "fallback-to-jest")]
    pub fallback_to_jest: bool,

    /// Force color output
    #[arg(long, conflicts_with = "no_colors")]
    pub colors: bool,

    /// Disable color output
    #[arg(long = "no-colors")]
    pub no_colors: bool,

    /// Show daemon status
    #[arg(long = "daemon-status")]
    pub daemon_status: bool,

    /// Stop the daemon
    #[arg(long = "daemon-stop")]
    pub daemon_stop: bool,

    /// Restart the daemon
    #[arg(long = "daemon-restart")]
    pub daemon_restart: bool,

    /// Health check - show detailed daemon health information
    #[arg(long = "daemon-health")]
    pub daemon_health: bool,
}

impl Args {
    /// Convert CLI args to a RunRequest for the daemon
    pub fn to_run_request(&self) -> Result<RunRequest> {
        let project_root = std::env::current_dir()?.to_string_lossy().to_string();

        Ok(RunRequest {
            project_root,
            patterns: self.patterns.clone(),
            flags: self.to_run_flags(),
        })
    }

    /// Extract just the RunFlags from args
    pub fn to_run_flags(&self) -> RunFlags {
        RunFlags {
            run_in_band: self.run_in_band,
            watch: self.watch || self.watch_all,
            bail: self.bail,
            json_output: self.json,
            machine_output: self.machine,
            max_workers: self.max_workers,
            config_path: self.config.clone(),
            only_changed: self.only_changed,
            find_related_tests: self.find_related_tests.clone(),
            update_snapshots: self.update_snapshots,
            coverage: self.coverage,
            test_name_pattern: self.test_name_pattern.clone(),
            verbose: self.verbose,
            pass_with_no_tests: self.pass_with_no_tests,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Args {
        let mut argv = vec!["jest"];
        argv.extend_from_slice(args);
        Args::try_parse_from(argv).unwrap()
    }

    #[test]
    fn bail_is_off_unless_given() {
        assert_eq!(parse(&[]).to_run_flags().bail, None);
    }

    #[test]
    fn bail_without_a_value_stops_after_one_failed_suite() {
        assert_eq!(parse(&["--bail"]).to_run_flags().bail, Some(1));
        assert_eq!(parse(&["-b"]).to_run_flags().bail, Some(1));
    }

    #[test]
    fn bail_accepts_a_count() {
        assert_eq!(parse(&["--bail=3"]).to_run_flags().bail, Some(3));
        assert_eq!(parse(&["-b=2"]).to_run_flags().bail, Some(2));
        assert_eq!(parse(&["--bail=0"]).to_run_flags().bail, Some(0));
    }

    #[test]
    fn bail_does_not_swallow_a_test_pattern() {
        let args = parse(&["--bail", "src/math"]);
        assert_eq!(args.bail, Some(1));
        assert_eq!(args.patterns, vec!["src/math".to_string()]);
    }

    #[test]
    fn bail_rejects_a_value_that_is_not_a_count() {
        assert!(Args::try_parse_from(["jest", "--bail=abc"]).is_err());
        assert!(Args::try_parse_from(["jest", "--bail=-1"]).is_err());
    }

    #[test]
    fn pass_with_no_tests_defaults_to_false() {
        let args = Args::try_parse_from(["jest"]).unwrap();
        assert!(!args.pass_with_no_tests);
        assert!(!args.to_run_flags().pass_with_no_tests);
    }

    #[test]
    fn pass_with_no_tests_reaches_run_flags() {
        let args = Args::try_parse_from(["jest", "--passWithNoTests", "src/"]).unwrap();
        assert!(args.pass_with_no_tests);
        assert!(args.to_run_flags().pass_with_no_tests);
        assert_eq!(args.patterns, vec!["src/".to_string()]);
    }

    #[test]
    fn pass_with_no_tests_uses_jest_spelling() {
        assert!(Args::try_parse_from(["jest", "--pass-with-no-tests"]).is_err());
    }

    #[test]
    fn help_links_to_the_real_project() {
        let help = Args::command().render_long_help().to_string();
        assert!(!help.contains("github.com/user/"), "{help}");
        assert!(
            help.contains("https://github.com/neul-labs/rjest"),
            "{help}"
        );
    }

    fn flags(argv: &[&str]) -> RunFlags {
        let mut full = vec!["jest"];
        full.extend_from_slice(argv);
        Args::try_parse_from(full).unwrap().to_run_flags()
    }

    #[test]
    fn no_flags_maps_to_defaults() {
        let f = flags(&[]);
        assert!(!f.run_in_band);
        assert!(!f.watch);
        assert_eq!(f.bail, None);
        assert!(!f.json_output);
        assert!(!f.machine_output);
        assert_eq!(f.max_workers, None);
        assert_eq!(f.config_path, None);
        assert!(!f.only_changed);
        assert!(f.find_related_tests.is_empty());
        assert!(!f.update_snapshots);
        assert!(!f.coverage);
        assert_eq!(f.test_name_pattern, None);
        assert!(!f.verbose);
    }

    #[test]
    fn run_in_band() {
        assert!(flags(&["--runInBand"]).run_in_band);
        assert!(flags(&["-i"]).run_in_band);
    }

    #[test]
    fn watch_and_watch_all_both_set_watch() {
        assert!(flags(&["--watch"]).watch);
        assert!(flags(&["--watchAll"]).watch);
    }

    #[test]
    fn bail() {
        assert_eq!(flags(&["--bail"]).bail, Some(1));
        assert_eq!(flags(&["-b"]).bail, Some(1));
    }

    #[test]
    fn json_and_machine_output() {
        let f = flags(&["--json"]);
        assert!(f.json_output);
        assert!(!f.machine_output);

        let f = flags(&["--machine"]);
        assert!(f.machine_output);
        assert!(!f.json_output);
    }

    #[test]
    fn max_workers() {
        assert_eq!(flags(&["--maxWorkers", "4"]).max_workers, Some(4));
        assert_eq!(flags(&["-w", "2"]).max_workers, Some(2));
    }

    #[test]
    fn config_path() {
        assert_eq!(
            flags(&["--config", "jest.config.js"])
                .config_path
                .as_deref(),
            Some("jest.config.js")
        );
        assert_eq!(
            flags(&["-c", "other.json"]).config_path.as_deref(),
            Some("other.json")
        );
    }

    #[test]
    fn only_changed() {
        assert!(flags(&["--onlyChanged"]).only_changed);
        assert!(flags(&["-o"]).only_changed);
    }

    #[test]
    fn find_related_tests_takes_several_files() {
        assert_eq!(
            flags(&["--findRelatedTests", "src/a.ts", "src/b.ts", "src/c.ts"]).find_related_tests,
            vec!["src/a.ts", "src/b.ts", "src/c.ts"]
        );
    }

    #[test]
    fn update_snapshots() {
        assert!(flags(&["--updateSnapshot"]).update_snapshots);
        assert!(flags(&["-u"]).update_snapshots);
    }

    #[test]
    fn coverage() {
        assert!(flags(&["--coverage"]).coverage);
    }

    #[test]
    fn test_name_pattern() {
        assert_eq!(
            flags(&["--testNamePattern", "adds numbers"])
                .test_name_pattern
                .as_deref(),
            Some("adds numbers")
        );
        assert_eq!(
            flags(&["-t", "^math"]).test_name_pattern.as_deref(),
            Some("^math")
        );
    }

    #[test]
    fn verbose() {
        assert!(flags(&["--verbose"]).verbose);
    }

    #[test]
    fn max_workers_percentages() {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1) as f64;
        assert_eq!(
            parse_max_workers("50%").unwrap(),
            ((cpus * 50.0 / 100.0).ceil() as u32).max(1)
        );
        assert_eq!(parse_max_workers("100%").unwrap(), cpus.max(1.0) as u32);
        assert_eq!(
            flags(&["--maxWorkers=50%"]).max_workers,
            Some(((cpus * 50.0 / 100.0).ceil() as u32).max(1))
        );
        assert!(parse_max_workers("abc").is_err());
        assert!(parse_max_workers("0").is_err());
    }

    #[test]
    fn positional_patterns_go_to_the_request() {
        let args = Args::try_parse_from(["jest", "src/math", "utils.test.ts", "--bail"]).unwrap();
        let request = args.to_run_request().unwrap();
        assert_eq!(request.patterns, vec!["src/math", "utils.test.ts"]);
        assert_eq!(request.flags.bail, Some(1));
        assert_eq!(
            request.project_root,
            std::env::current_dir().unwrap().to_string_lossy()
        );
    }
}
