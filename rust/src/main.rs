//! Bjorn Rust port — engine-core entry point.
//!
//! Mirrors `bjorn_reborn/engine.py __main__`: builds the intelligence stack
//! (StatisticsTracker + SmartConnectivityManager -> BjornOrchestrator) and
//! runs the orchestration loop with a mock display until interrupted.
//!
//! Dev hatches (documented deviations for testability, mirroring how the
//! Python original is driven in development):
//!   --once            run exactly one loop iteration, then exit
//!   --iterations N    run N loop iterations, then exit
//!   --mock            use MockConnectivityManager telemetry (~100 +/- 5)
//!   (no flags)        run the loop forever, like engine.py __main__

mod connectivity;
mod engine;
mod intel;

use connectivity::{MockConnectivityManager, SmartConnectivityManager};
use engine::{main_loop, BjornOrchestrator, MockDisplay};
use intel::StatisticsTracker;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let use_mock = args.iter().any(|a| a == "--mock");
    let iterations = parse_iterations(&args);

    // Parity with engine.py __main__:
    //   stat_tracker = StatisticsTracker()
    //   conn_manager = SmartConnectivityManager()
    //   engine_brain = BjornOrchestrator(stat_tracker, conn_manager)
    let tracker = StatisticsTracker::new();
    let display_engine = MockDisplay;

    if use_mock {
        let mut mock = MockConnectivityManager::new();
        let connectivity = SmartConnectivityManager::new();
        let mut engine_brain = BjornOrchestrator::new(tracker, connectivity);
        run_with_mock(&mut engine_brain, &display_engine, &mut mock, iterations);
    } else {
        let connectivity = SmartConnectivityManager::new();
        let mut engine_brain = BjornOrchestrator::new(tracker, connectivity);
        main_loop(&mut engine_brain, &display_engine, iterations);
    }
}

/// Mock-driven variant of the loop (parity with `MockConnectivityManager`
/// development usage): telemetry comes from the mock, everything else runs
/// through the real engine.
fn run_with_mock(
    orchestrator: &mut BjornOrchestrator,
    display: &MockDisplay,
    mock: &mut MockConnectivityManager,
    iterations: Option<usize>,
) {
    println!("Starting OS-driven Orchestration Loop...");
    let mut count: usize = 0;
    loop {
        orchestrator.topology_monitor.check_for_changes();
        let current_val = mock.get_telemetry();
        orchestrator.process_signal(current_val);
        display.refresh(orchestrator.current_mode(), current_val);
        count += 1;
        if let Some(n) = iterations {
            if count >= n {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// Parses `--once` (1 iteration) and `--iterations N`; `None` = run forever.
fn parse_iterations(args: &[String]) -> Option<usize> {
    if args.iter().any(|a| a == "--once") {
        return Some(1);
    }
    if let Some(pos) = args.iter().position(|a| a == "--iterations") {
        if let Some(v) = args.get(pos + 1).and_then(|v| v.parse::<usize>().ok()) {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_iterations_flags() {
        let none: Vec<String> = vec![];
        assert_eq!(parse_iterations(&none), None); // default: forever

        let once: Vec<String> = vec!["--once".to_string()];
        assert_eq!(parse_iterations(&once), Some(1));

        let n: Vec<String> = vec!["--iterations".to_string(), "3".to_string()];
        assert_eq!(parse_iterations(&n), Some(3));

        let combined: Vec<String> = vec![
            "--mock".to_string(),
            "--iterations".to_string(),
            "7".to_string(),
        ];
        assert_eq!(parse_iterations(&combined), Some(7));

        let malformed: Vec<String> = vec!["--iterations".to_string()];
        assert_eq!(parse_iterations(&malformed), None); // missing value -> default
    }
}
