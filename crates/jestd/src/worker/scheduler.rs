//! Hands jobs to a fixed set of workers one at a time, so that a run can stop
//! scheduling new jobs part way through (used for `--bail`).

use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread;

/// Run `jobs` on `num_workers` threads and return one entry per job, in job order.
///
/// A job is handed to a worker only when that worker is free. After each
/// finished job, `should_stop` is called with its result; once it returns
/// `true`, no further job is started. Jobs that are already running still
/// finish and their results are kept. Jobs that were never started are `None`.
///
/// `run` gets the index of the worker thread (`0..num_workers`) and the job.
/// If `run` panics, the job's result is `on_panic()`.
pub(crate) fn run_jobs<J, R, Run, OnPanic, Stop>(
    jobs: Vec<J>,
    num_workers: usize,
    run: Run,
    on_panic: OnPanic,
    mut should_stop: Stop,
) -> Vec<Option<R>>
where
    J: Send,
    R: Send,
    Run: Fn(usize, J) -> R + Sync,
    OnPanic: Fn() -> R + Sync,
    Stop: FnMut(&R) -> bool,
{
    let num_jobs = jobs.len();
    let mut results: Vec<Option<R>> = (0..num_jobs).map(|_| None).collect();
    if num_jobs == 0 {
        return results;
    }
    let num_workers = num_workers.clamp(1, num_jobs);

    let (job_tx, job_rx) = channel::<(usize, J)>();
    let (result_tx, result_rx) = channel::<(usize, R)>();
    let job_rx = Arc::new(Mutex::new(job_rx));
    let run = &run;
    let on_panic = &on_panic;

    thread::scope(|scope| {
        for worker_index in 0..num_workers {
            let job_rx = Arc::clone(&job_rx);
            let result_tx = result_tx.clone();
            scope.spawn(move || loop {
                let next = match job_rx.lock() {
                    Ok(rx) => rx.recv(),
                    // Another thread panicked while holding the queue lock;
                    // the lock is only held around recv(), so the queue is intact.
                    Err(poisoned) => poisoned.into_inner().recv(),
                };
                let Ok((index, job)) = next else {
                    // Queue closed: nothing more will be scheduled
                    break;
                };
                let result = panic::catch_unwind(AssertUnwindSafe(|| run(worker_index, job)))
                    .unwrap_or_else(|_| on_panic());
                if result_tx.send((index, result)).is_err() {
                    break;
                }
            });
        }
        drop(result_tx);

        let mut pending = jobs.into_iter().enumerate();
        let mut in_flight = 0usize;

        // Start one job per worker
        for job in pending.by_ref().take(num_workers) {
            if job_tx.send(job).is_ok() {
                in_flight += 1;
            }
        }

        let mut stopped = false;
        while in_flight > 0 {
            let Ok((index, result)) = result_rx.recv() else {
                break;
            };
            in_flight -= 1;
            if !stopped && should_stop(&result) {
                stopped = true;
            }
            results[index] = Some(result);

            // A worker is free again: give it the next job unless the run is stopping
            if !stopped {
                if let Some(job) = pending.next() {
                    if job_tx.send(job).is_ok() {
                        in_flight += 1;
                    }
                }
            }
        }

        // Let the worker threads exit
        drop(job_tx);
    });

    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// Job outcome used by the tests: `true` is a passing file, `false` a failing one
    fn stop_after(threshold: usize) -> impl FnMut(&bool) -> bool {
        let mut failed = 0;
        move |passed: &bool| {
            if !*passed {
                failed += 1;
            }
            threshold > 0 && failed >= threshold
        }
    }

    #[test]
    fn runs_every_job_when_nothing_stops_it() {
        let started = AtomicUsize::new(0);
        let results = run_jobs(
            vec![true, false, true, false, true],
            3,
            |_, passed| {
                started.fetch_add(1, Ordering::SeqCst);
                passed
            },
            || false,
            stop_after(0),
        );
        assert_eq!(started.load(Ordering::SeqCst), 5);
        assert_eq!(
            results,
            vec![Some(true), Some(false), Some(true), Some(false), Some(true)]
        );
    }

    #[test]
    fn stops_scheduling_after_the_first_failure() {
        let started = AtomicUsize::new(0);
        let results = run_jobs(
            vec![true, false, true, true, true],
            1,
            |_, passed| {
                started.fetch_add(1, Ordering::SeqCst);
                passed
            },
            || false,
            stop_after(1),
        );
        assert_eq!(started.load(Ordering::SeqCst), 2);
        assert_eq!(results, vec![Some(true), Some(false), None, None, None]);
    }

    #[test]
    fn stops_after_n_failures() {
        let results = run_jobs(
            vec![false, true, false, false, true, true],
            1,
            |_, passed| passed,
            || false,
            stop_after(2),
        );
        assert_eq!(
            results,
            vec![Some(false), Some(true), Some(false), None, None, None]
        );
    }

    #[test]
    fn running_files_finish_but_no_new_ones_start() {
        // Two workers: job 0 fails at once while job 1 is still running.
        // Job 1 must finish; jobs 2.. must never start.
        let started = AtomicUsize::new(0);
        let results = run_jobs(
            vec![(false, 0u64), (true, 200), (true, 0), (true, 0), (true, 0)],
            2,
            |_, (passed, sleep_ms)| {
                started.fetch_add(1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(sleep_ms));
                passed
            },
            || false,
            stop_after(1),
        );
        assert_eq!(started.load(Ordering::SeqCst), 2);
        assert_eq!(results, vec![Some(false), Some(true), None, None, None]);
    }

    #[test]
    fn a_panicking_job_counts_as_its_on_panic_result() {
        let results = run_jobs(
            vec![true, true, true],
            2,
            |_, passed| {
                if passed {
                    panic!("worker blew up");
                }
                passed
            },
            || false,
            stop_after(0),
        );
        assert_eq!(results, vec![Some(false), Some(false), Some(false)]);
    }

    #[test]
    fn each_thread_gets_its_own_worker_index() {
        let results = run_jobs(
            (0..20).collect::<Vec<_>>(),
            4,
            |worker, _| worker,
            || usize::MAX,
            |_| false,
        );
        assert!(results.iter().all(|r| matches!(r, Some(w) if *w < 4)));
    }

    #[test]
    fn no_jobs_means_no_results() {
        let results: Vec<Option<bool>> =
            run_jobs(Vec::<bool>::new(), 4, |_, p| p, || false, |_| true);
        assert!(results.is_empty());
    }
}
