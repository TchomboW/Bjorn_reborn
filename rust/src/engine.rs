//! Rust port of `bjorn_reborn/engine.py` — the central intelligence-driven
//! state machine. Sync mirror of the asyncio original; log/message formats
//! match the Python original so outputs can be diffed for parity.

use std::thread;
use std::time::Duration;

use crate::connectivity::SmartConnectivityManager;
use crate::intel::StatisticsTracker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Stable,
    Alert,
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Mode::Stable => "STABLE",
                Mode::Alert => "ALERT",
            }
        )
    }
}

/// Monitors changes in the system's network interfaces
/// (port of `engine.py::NetworkTopologyMonitor`).
pub struct NetworkTopologyMonitor {
    manager: SmartConnectivityManager,
    last_interface: Option<String>,
}

impl NetworkTopologyMonitor {
    pub fn new(manager: SmartConnectivityManager) -> Self {
        Self {
            manager,
            last_interface: None,
        }
    }

    /// True when a new primary interface was detected (mirrors
    /// `check_for_changes`: first detection always counts as a change).
    pub fn check_for_changes(&mut self) -> bool {
        let current_path = match self.manager.get_best_path() {
            Some(p) => p,
            None => return false,
        };
        if self.last_interface.as_deref() != Some(current_path.name.as_str()) {
            let last = self.last_interface.as_deref().unwrap_or("None");
            println!(
                "NETWORK TOPOLOGY CHANGE DETECTED: {last} -> {}",
                current_path.name
            );
            self.last_interface = Some(current_path.name);
            return true;
        }
        false
    }
}

/// The central intelligence-driven state machine
/// (port of `engine.py::BjornOrchestrator`).
pub struct BjornOrchestrator {
    pub tracker: StatisticsTracker,
    pub connectivity: SmartConnectivityManager,
    pub topology_monitor: NetworkTopologyMonitor,
    current_mode: Mode,
}

impl BjornOrchestrator {
    /// Mirrors `BjornOrchestrator.__init__`. The Python original shares one
    /// connectivity instance with the topology monitor; here the monitor gets
    /// its own view of the stack — `get_best_path` rescans each call, so
    /// observable behavior is identical.
    pub fn new(tracker: StatisticsTracker, connectivity: SmartConnectivityManager) -> Self {
        Self {
            topology_monitor: NetworkTopologyMonitor::new(SmartConnectivityManager::new()),
            tracker,
            connectivity,
            current_mode: Mode::Stable,
        }
    }

    /// Primary entry point for a new environmental signal (port of
    /// `process_signal`). Anomaly -> ALERT; normal observation while in ALERT
    /// recovers to STABLE. Note (parity): the anomaly branch does NOT record
    /// the observation, exactly like Python.
    pub fn process_signal(&mut self, value: f64) {
        if self.tracker.is_anomaly(value, 3.0) {
            println!("!!! ANOMALY DETECTED !!! [Value: {}]", value);
            self.transition_to(Mode::Alert);
        } else {
            self.tracker.add_observation(value);
            if self.current_mode == Mode::Alert {
                self.transition_to(Mode::Stable);
            }
        }
    }

    /// Mode transition with same-mode no-op guard (port of `transition_to`).
    pub fn transition_to(&mut self, new_mode: Mode) {
        if self.current_mode == new_mode {
            return;
        }
        println!("MODE TRANSITION: {} -> {new_mode}", self.current_mode);
        self.current_mode = new_mode;
        self.on_mode_change();
    }

    /// Hook for UI refresh side effects (port of `on_mode_change`; no-op here,
    /// as in Python — the display refresh happens in `main_loop`).
    pub fn on_mode_change(&mut self) {}

    pub fn current_mode(&self) -> Mode {
        self.current_mode
    }
}

/// Mock display (port of `engine.py __main__`'s `MockDisplay`).
pub struct MockDisplay;

impl MockDisplay {
    pub fn refresh(&self, mode: Mode, val: f64) {
        println!("[MOCK DISPLAY] Mode: {mode} | Signal: {val}");
    }
}

/// The continuous loop that pulls live data and monitors network topology
/// (port of `engine.py::main_loop`). Sync mirror of the asyncio original;
/// `iterations: None` runs until interrupted (like Python's KeyboardInterrupt
/// handling in `__main__`), `Some(n)` bounds it for smoke tests and CI.
pub fn main_loop(
    orchestrator: &mut BjornOrchestrator,
    display: &MockDisplay,
    iterations: Option<usize>,
) {
    println!("Starting OS-driven Orchestration Loop...");
    let mut count: usize = 0;
    loop {
        // 1. Monitor for Network Topology changes (e.g., plugging in Ethernet)
        orchestrator.topology_monitor.check_for_changes();

        // 2. Fetch real-world telemetry from the best available path
        let current_val = orchestrator.connectivity.get_telemetry();

        // 3. Process the signal through the intelligence layer
        orchestrator.process_signal(current_val);

        // 4. Trigger UI Refresh if a display engine is provided
        display.refresh(orchestrator.current_mode(), current_val);

        count += 1;
        if let Some(n) = iterations {
            if count >= n {
                break;
            }
        }
        thread::sleep(Duration::from_secs(2)); // mirrors asyncio.sleep(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orchestrator() -> BjornOrchestrator {
        BjornOrchestrator::new(StatisticsTracker::new(), SmartConnectivityManager::new())
    }

    /// Seeds 5 observations so the anomaly guard (>= 5) can fire.
    fn seeded() -> StatisticsTracker {
        let mut t = StatisticsTracker::new();
        for v in [10.0, 12.0, 11.0, 13.0, 12.0] {
            t.add_observation(v);
        }
        t
    }

    #[test]
    fn starts_in_stable_mode() {
        let orch = orchestrator();
        assert_eq!(orch.current_mode(), Mode::Stable);
    }

    #[test]
    fn transition_to_alert_changes_mode() {
        let mut orch = orchestrator();
        orch.transition_to(Mode::Alert);
        assert_eq!(orch.current_mode(), Mode::Alert);
    }

    #[test]
    fn transition_to_same_mode_is_noop() {
        let mut orch = orchestrator();
        orch.transition_to(Mode::Stable); // already Stable — must be a no-op
        assert_eq!(orch.current_mode(), Mode::Stable);
        orch.transition_to(Mode::Alert);
        orch.transition_to(Mode::Alert); // no-op, must not panic
        assert_eq!(orch.current_mode(), Mode::Alert);
    }

    #[test]
    fn real_anomaly_triggers_alert_and_is_not_recorded() {
        // With the REAL StatisticsTracker (no stub): 5 seeded observations,
        // then an outlier. Anomaly branch must NOT add_observation (parity).
        let mut orch = BjornOrchestrator::new(seeded(), SmartConnectivityManager::new());
        orch.process_signal(100.0);
        assert_eq!(orch.current_mode(), Mode::Alert);
        // Window still holds exactly the 5 seeded values (outlier not recorded).
        assert_eq!(orch.tracker.len(), 5);
    }

    #[test]
    fn recovers_from_alert_on_normal_signal() {
        let mut orch = BjornOrchestrator::new(seeded(), SmartConnectivityManager::new());
        orch.process_signal(100.0); // -> ALERT
        assert_eq!(orch.current_mode(), Mode::Alert);
        orch.process_signal(12.0); // normal (inside 3-sigma band) -> STABLE
        assert_eq!(orch.current_mode(), Mode::Stable);
    }

    #[test]
    fn process_signal_keeps_stable_when_stable() {
        let mut orch = orchestrator(); // empty tracker: < 5 guard
        orch.process_signal(1.0); // not an anomaly; mode stays Stable
        assert_eq!(orch.current_mode(), Mode::Stable);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn topology_monitor_detects_first_interface_change() {
        // Ground truth: does the stack expose any interface at all?
        let mut probe = SmartConnectivityManager::new();
        let has_paths = probe.get_best_path().is_some();

        let mut mon = NetworkTopologyMonitor::new(SmartConnectivityManager::new());
        // First check: last_interface is None -> any interface counts as a change.
        let changed = mon.check_for_changes();
        assert_eq!(changed, has_paths);
        if changed {
            // Second check with an unchanged stack: no change.
            assert!(!mon.check_for_changes());
        }
    }

    #[test]
    fn bounded_main_loop_runs_without_panic() {
        let mut orch = orchestrator();
        let display = MockDisplay;
        main_loop(&mut orch, &display, Some(2)); // bounded: 2 iterations
    }

    #[test]
    fn mode_display_matches_python_strings() {
        assert_eq!(Mode::Stable.to_string(), "STABLE");
        assert_eq!(Mode::Alert.to_string(), "ALERT");
    }
}
