//! Rust port of `bjorn_reborn/connectivity.py` — OS network-stack inspection.
//!
//! Wired (Ethernet) paths get priority 10, wireless 50 (LOWER number = higher
//! importance, exactly like Python). Telemetry = nmcli WiFi strength when
//! available (5s timeout, mirrors `asyncio.wait_for`), else a stable base
//! (wired 100.0 / wireless 85.0) plus jitter in [-2, 2] — the stdlib stand-in
//! for Python's `random.uniform`.

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// A discovered network interface with capabilities
/// (port of `connectivity.py::NetworkPath`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPath {
    pub name: String,
    pub is_wireless: bool,
    /// LOWER number = HIGHER importance: wired 10, wireless 50.
    pub priority: i32,
}

/// xorshift64 PRNG for telemetry jitter (stdlib has no `rand`; seeded from
/// the clock so runs differ like Python's `random.uniform` does).
struct Jitter(u64);

impl Jitter {
    fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x2545_F491_4F6C_DD1D);
        Jitter(seed | 1)
    }

    /// Uniform in `[lo, hi)` — mirrors `random.uniform(lo, hi)`.
    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        let u = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) % 10_000_000) as f64 / 10_000_000.0;
        lo + u * (hi - lo)
    }
}

/// Real-world connectivity monitor inspecting the OS network stack
/// (port of `connectivity.py::SmartConnectivityManager`).
pub struct SmartConnectivityManager {
    active_path: Option<NetworkPath>,
    jitter: Jitter,
}

impl SmartConnectivityManager {
    pub fn new() -> Self {
        Self {
            active_path: None,
            jitter: Jitter::new(),
        }
    }

    /// Scans `/sys/class/net` for hardware-level interfaces
    /// (port of `_get_all_interfaces`). Wireless detection uses the sysfs
    /// `wireless/` directory indicator, exactly like the Python original.
    pub fn get_all_interfaces(&mut self) -> Vec<NetworkPath> {
        let mut paths = Vec::new();
        let net_dir = Path::new("/sys/class/net");
        match fs::read_dir(net_dir) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    if let Some(name) = entry.file_name().to_str() {
                        let is_wireless = net_dir.join(name).join("wireless").exists();
                        // Wired (Ethernet) = 10 (high priority), Wireless = 50.
                        let priority = if is_wireless { 50 } else { 10 };
                        paths.push(NetworkPath {
                            name: name.to_string(),
                            is_wireless,
                            priority,
                        });
                    }
                }
            }
            Err(e) => eprintln!("[connectivity] Interface scan failed: {e}"),
        }
        paths
    }

    /// Best current path by priority; `None` when no interfaces exist
    /// (port of `get_best_path`; `min_by_key` returns the FIRST minimum,
    /// matching Python's stable `sorted(...)[0]`).
    pub fn get_best_path(&mut self) -> Option<NetworkPath> {
        let mut available = self.get_all_interfaces();
        if available.is_empty() {
            return None;
        }
        // Sort by priority (lowest number first), mirroring the Python sort.
        available.sort_by_key(|p| p.priority);
        self.active_path = Some(available.remove(0));
        self.active_path.clone()
    }

    /// Health score 0–100 (port of `get_telemetry`): real nmcli WiFi signal
    /// strength when the command succeeds, else stable base + jitter.
    pub fn get_telemetry(&mut self) -> f64 {
        let path = match self.get_best_path() {
            Some(p) => p,
            None => return 0.0,
        };
        // Real RSSI-based telemetry using nmcli, with a 5s timeout that
        // mirrors Python's `asyncio.wait_for(proc.communicate(), timeout=5.0)`.
        if let Some(strength) = Self::nmcli_strength_timeout(5) {
            return strength;
        }
        // Fallback: base signal with realistic variance (mirrors Python).
        let base = if path.is_wireless { 85.0 } else { 100.0 };
        base + self.jitter.uniform(-2.0, 2.0)
    }

    /// Active interface name, or `"none"` before the first scan
    /// (port of `get_active_interface_name`).
    #[allow(dead_code)] // parity API — exercised by tests and dev builds
    pub fn get_active_interface_name(&self) -> String {
        match &self.active_path {
            Some(p) => p.name.clone(),
            None => "none".to_string(),
        }
    }

    /// Runs `nmcli -t -f strength dev wifi` with a hard timeout, returning the
    /// parsed signal percentage. `None` on: command missing/failure, empty
    /// output, unparseable output, or timeout (mirrors Python's except-pass).
    fn nmcli_strength_timeout(secs: u64) -> Option<f64> {
        let child: Child = match Command::new("nmcli")
            .args(["-t", "-f", "strength", "dev", "wifi"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return None, // command not installed
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // wait_with_output reaps the child and returns stdout+stderr+status.
            let _ = tx.send(child.wait_with_output());
        });
        let output = match rx.recv_timeout(Duration::from_secs(secs)) {
            Ok(Ok(out)) => out,
            _ => return None, // timeout or send failure
        };
        if output.status.success() && !output.stdout.is_empty() {
            String::from_utf8(output.stdout)
                .ok()?
                .trim()
                .parse::<f64>()
                .ok()
        } else {
            None
        }
    }
}

impl Default for SmartConnectivityManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Development mock (port of `MockConnectivityManager`): stable ~100 signal,
/// selectable at runtime via the `--mock` flag.
pub struct MockConnectivityManager {
    jitter: Jitter,
}

impl MockConnectivityManager {
    pub fn new() -> Self {
        Self {
            jitter: Jitter::new(),
        }
    }

    pub fn get_telemetry(&mut self) -> f64 {
        100.0 + self.jitter.uniform(-5.0, 5.0)
    }
}

impl Default for MockConnectivityManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_path_priorities_match_python() {
        let wired = NetworkPath {
            name: "eth0".to_string(),
            is_wireless: false,
            priority: 10,
        };
        let wifi = NetworkPath {
            name: "wlan0".to_string(),
            is_wireless: true,
            priority: 50,
        };
        assert!(wired.priority < wifi.priority);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn scans_real_interfaces_on_linux() {
        let mut mgr = SmartConnectivityManager::new();
        let paths = mgr.get_all_interfaces();
        // Every Linux box has at least `lo`; sysfs must be readable.
        assert!(!paths.is_empty(), "/sys/class/net scan found nothing");
        // Priorities are only ever the two Python-defined values.
        assert!(paths.iter().all(|p| p.priority == 10 || p.priority == 50));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn best_path_is_lowest_priority_and_recorded() {
        let mut mgr = SmartConnectivityManager::new();
        assert_eq!(mgr.get_active_interface_name(), "none"); // before first scan
        let best = mgr.get_best_path();
        assert!(best.is_some());
        let best = best.unwrap();
        assert!(best.priority == 10 || best.priority == 50);
        assert_ne!(mgr.get_active_interface_name(), "none"); // recorded after scan
        assert_eq!(mgr.get_active_interface_name(), best.name);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn telemetry_stays_in_physical_range() {
        let mut mgr = SmartConnectivityManager::new();
        let v = mgr.get_telemetry();
        // nmcli strength is 0-100; fallback bases are 85/100 with +/-2 jitter.
        // Upper bound 102 covers jitter; nmcli path cannot exceed 100.
        assert!((0.0..=102.0).contains(&v), "telemetry {v} out of range");
    }

    #[test]
    fn mock_telemetry_matches_python_mock() {
        let mut mock = MockConnectivityManager::new();
        for _ in 0..20 {
            let v = mock.get_telemetry();
            assert!(
                (95.0..=105.0).contains(&v),
                "mock telemetry {v} out of range"
            );
        }
    }

    #[test]
    fn jitter_stays_within_bounds() {
        let mut j = Jitter::new();
        for _ in 0..1000 {
            let v = j.uniform(-2.0, 2.0);
            assert!((-2.0..2.0).contains(&v));
        }
    }
}
