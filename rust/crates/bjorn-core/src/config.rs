//! Configuration + shared runtime state.
//!
//! Parity with `utils/shared.py::SharedData`:
//! - identical directory/file layout under the state root
//! - identical default config values (the `__title_*` UI-grouping keys are
//!   dropped — they carry no behavior; serde ignores unknown keys on load, so
//!   an old `shared_config.json` from the Python version still loads)
//! - load semantics: defaults, then file overrides (mirrors
//!   `self.config.update(json.load(f))`)
//!
//! Better-than-Python notes (documented deviations):
//! - config is `RwLock<BjornConfig>` instead of scattered attributes
//! - runtime status uses mutexes/atomics instead of `getattr`-style strings
//! - the Pi-Zero-W OOM pause is config-driven (`low_memory_threshold_mb`,
//!   default 0 = disabled) instead of a hard-coded 50 MB check

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Default port sweep list — parity with `get_default_config()["portlist"]`.
const DEFAULT_PORTLIST: &[u16] = &[
    20, 21, 22, 23, 25, 53, 69, 80, 110, 111, 135, 137, 139, 143, 161, 162, 389, 443, 445, 512,
    513, 514, 587, 636, 993, 995, 1080, 1433, 1521, 2049, 3306, 3389, 5000, 5001, 5432, 5900, 8080,
    8443, 9090, 10000,
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BjornConfig {
    // -- behavior flags (parity names) --
    pub manual_mode: bool,
    pub websrv: bool,
    pub web_increment: bool,
    pub debug_mode: bool,
    pub scan_vuln_running: bool,
    pub retry_success_actions: bool,
    pub retry_failed_actions: bool,
    pub blacklistcheck: bool,
    pub displaying_csv: bool,
    pub log_debug: bool,
    pub log_info: bool,
    pub log_warning: bool,
    pub log_error: bool,
    pub log_critical: bool,

    // -- delays (seconds; parity names) --
    pub startup_delay: u64,
    pub web_delay: u64,
    pub screen_delay: u64,
    pub comment_delaymin: u64,
    pub comment_delaymax: u64,
    pub livestatus_delay: u64,
    pub image_display_delaymin: u64,
    pub image_display_delaymax: u64,
    pub scan_interval: u64,
    pub scan_vuln_interval: u64,
    pub failed_retry_delay: u64,
    pub success_retry_delay: u64,

    // -- display (parity names) --
    pub ref_width: i32,
    pub ref_height: i32,
    pub epd_type: String,

    // -- lists (parity names) --
    pub portlist: Vec<u16>,
    pub mac_scan_blacklist: Vec<String>,
    pub ip_scan_blacklist: Vec<String>,
    pub steal_file_names: Vec<String>,
    pub steal_file_extensions: Vec<String>,

    // -- network (parity names) --
    pub nmap_scan_aggressivity: String,
    pub portstart: u16,
    pub portend: u16,

    // -- per-protocol time waits (parity names) --
    pub timewait_smb: u64,
    pub timewait_ssh: u64,
    pub timewait_telnet: u64,
    pub timewait_ftp: u64,
    pub timewait_sql: u64,
    pub timewait_rdp: u64,

    // -- Rust-rewrite additions (better defaults for the laptop; no Python
    //    equivalent — the Python original hard-coded Pi Zero W limits) --
    /// Concurrent TCP probes during a discovery sweep. Python: semaphore of 8.
    pub scan_concurrency: usize,
    /// Per-connection probe timeout, milliseconds. Python: 2 s hard-coded.
    pub connect_timeout_ms: u64,
    /// Concurrent credential attempts inside one bruteforce action.
    /// Python: 40 threads (SSH), 3-worker executor overall.
    pub brute_force_concurrency: usize,
    /// Concurrent actions the orchestrator runs at once. Python: 3 (Pi limit).
    pub action_concurrency: usize,
    /// Pause the loop when MemAvailable < this many MB. 0 disables the
    /// Pi-Zero-W OOM watcher entirely (32 GB laptop does not need it).
    pub low_memory_threshold_mb: u64,
    /// Web UI port. Python: 8000 with increment-on-conflict.
    pub web_port: u16,
}

impl Default for BjornConfig {
    fn default() -> Self {
        Self {
            manual_mode: false,
            websrv: true,
            web_increment: false,
            debug_mode: true,
            scan_vuln_running: false,
            retry_success_actions: false,
            retry_failed_actions: true,
            blacklistcheck: true,
            displaying_csv: true,
            log_debug: true,
            log_info: true,
            log_warning: true,
            log_error: true,
            log_critical: true,
            startup_delay: 10,
            web_delay: 2,
            screen_delay: 1,
            comment_delaymin: 15,
            comment_delaymax: 30,
            livestatus_delay: 8,
            image_display_delaymin: 2,
            image_display_delaymax: 8,
            scan_interval: 180,
            scan_vuln_interval: 900,
            failed_retry_delay: 600,
            success_retry_delay: 900,
            ref_width: 122,
            ref_height: 250,
            epd_type: "epd2in13_V4".to_string(),
            portlist: DEFAULT_PORTLIST.to_vec(),
            mac_scan_blacklist: Vec::new(),
            ip_scan_blacklist: Vec::new(),
            steal_file_names: vec!["ssh.csv".to_string(), "hack.txt".to_string()],
            steal_file_extensions: vec![
                ".bjorn".to_string(),
                ".hack".to_string(),
                ".flag".to_string(),
            ],
            nmap_scan_aggressivity: "-T2".to_string(),
            portstart: 1,
            portend: 2,
            timewait_smb: 0,
            timewait_ssh: 0,
            timewait_telnet: 0,
            timewait_ftp: 0,
            timewait_sql: 0,
            timewait_rdp: 0,
            scan_concurrency: 512,
            connect_timeout_ms: 1500,
            brute_force_concurrency: 32,
            action_concurrency: 16,
            low_memory_threshold_mb: 0,
            web_port: 8000,
        }
    }
}

/// Counters mirrored from `SharedData::initialize_variables` + `update_stats`.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Counters {
    pub targetnbr: u64,
    pub portnbr: u64,
    pub vulnnbr: u64,
    pub crednbr: u64,
    pub datanbr: u64,
    pub zombiesnbr: u64,
    pub coinnbr: u64,
    pub levelnbr: u64,
    pub networkkbnbr: u64,
    pub attacksnbr: u64,
}

/// Cross-thread runtime status (parity with the `bjorn*` status attributes
/// and `*_should_exit` flags on SharedData).
#[derive(Debug, Default)]
pub struct RuntimeState {
    pub orch_status: Mutex<String>,
    pub status_text: Mutex<String>,
    pub status_text2: Mutex<String>,
    pub says: Mutex<String>,
    pub counters: Mutex<Counters>,
    pub orchestrator_should_exit: std::sync::atomic::AtomicBool,
    pub webapp_should_exit: std::sync::atomic::AtomicBool,
    pub display_should_exit: std::sync::atomic::AtomicBool,
    pub low_memory_mode: std::sync::atomic::AtomicBool,
    pub wifichanged: std::sync::atomic::AtomicBool,
}

impl RuntimeState {
    fn locked<T>(m: &Mutex<String>, f: impl FnOnce(&mut String) -> T) -> T {
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }
    pub fn set_orch_status(&self, v: &str) {
        Self::locked(&self.orch_status, |s| *s = v.to_string());
    }
    pub fn get_orch_status(&self) -> String {
        Self::locked(&self.orch_status, |s| s.clone())
    }
    pub fn set_status_text(&self, v: &str) {
        Self::locked(&self.status_text, |s| *s = v.to_string());
    }
    pub fn get_status_text(&self) -> String {
        Self::locked(&self.status_text, |s| s.clone())
    }
    pub fn set_status_text2(&self, v: &str) {
        Self::locked(&self.status_text2, |s| *s = v.to_string());
    }
    pub fn get_status_text2(&self) -> String {
        Self::locked(&self.status_text2, |s| s.clone())
    }
    pub fn set_says(&self, v: &str) {
        Self::locked(&self.says, |s| *s = v.to_string());
    }
    pub fn get_says(&self) -> String {
        Self::locked(&self.says, |s| s.clone())
    }
    pub fn snapshot_counters(&self) -> Counters {
        *self.counters.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn update_counters(&self, f: impl FnOnce(&mut Counters)) {
        let mut g = self.counters.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g);
    }
}

/// Filesystem layout under the state root (parity with `initialize_paths`).
pub struct SharedData {
    pub root: PathBuf,
    config: RwLock<BjornConfig>,
    pub rt: Arc<RuntimeState>,
}

impl SharedData {
    /// Opens (or initializes) the state directory. Creates the full directory
    /// tree, writes `shared_config.json` + `actions.json` + `netkb.csv`
    /// headers on first run (parity with `setup_environment`).
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        let me = Self {
            root: root.clone(),
            config: RwLock::new(BjornConfig::default()),
            rt: Arc::new(RuntimeState::default()),
        };
        me.ensure_dirs()?;
        // Load user config over defaults (parity: file wins, missing = default)
        let loaded = me.load_config()?;
        *me.config.write().unwrap() = loaded;
        // Auto-blacklist the local MAC (parity: update_mac_blacklist)
        me.add_local_mac_to_blacklist()?;
        me.save_config()?;
        me.write_actions_json()?;
        me.init_netkb()?;
        me.init_livestatus()?;
        me.init_default_dictionaries()?;
        // initial status strings (parity: initialize_variables)
        me.rt.set_orch_status("IDLE");
        me.rt.set_status_text("IDLE");
        me.rt.set_status_text2("Awakening...");
        me.rt.set_says("Hacking away...");
        Ok(me)
    }

    // ---- paths (parity names) ----
    pub fn configdir(&self) -> PathBuf {
        self.root.join("config")
    }
    pub fn datadir(&self) -> PathBuf {
        self.root.join("data")
    }
    pub fn shared_config_json(&self) -> PathBuf {
        self.root.join("config/shared_config.json")
    }
    pub fn actions_file(&self) -> PathBuf {
        self.root.join("config/actions.json")
    }
    pub fn netkbfile(&self) -> PathBuf {
        self.root.join("data/netkb.csv")
    }
    pub fn livestatusfile(&self) -> PathBuf {
        self.root.join("data/livestatus.csv")
    }
    pub fn logsdir(&self) -> PathBuf {
        self.root.join("data/logs")
    }
    pub fn webconsolelog(&self) -> PathBuf {
        self.root.join("data/logs/temp_log.txt")
    }
    pub fn scan_results_dir(&self) -> PathBuf {
        self.root.join("data/output/scan_results")
    }
    pub fn crackedpwddir(&self) -> PathBuf {
        self.root.join("data/output/crackedpwd")
    }
    pub fn datastolendir(&self) -> PathBuf {
        self.root.join("data/output/data_stolen")
    }
    pub fn zombiesdir(&self) -> PathBuf {
        self.root.join("data/output/zombies")
    }
    pub fn vulnerabilities_dir(&self) -> PathBuf {
        self.root.join("data/output/vulnerabilities")
    }
    pub fn dictionarydir(&self) -> PathBuf {
        self.root.join("data/input/dictionary")
    }
    pub fn usersfile(&self) -> PathBuf {
        self.dictionarydir().join("users.txt")
    }
    pub fn passwordsfile(&self) -> PathBuf {
        self.dictionarydir().join("passwords.txt")
    }
    pub fn comments_file(&self) -> PathBuf {
        self.root.join("resources/comments/comments.json")
    }
    pub fn vuln_summary_file(&self) -> PathBuf {
        self.vulnerabilities_dir().join("vulnerability_summary.csv")
    }
    pub fn cracked(&self, proto: &str) -> PathBuf {
        self.crackedpwddir().join(format!("{proto}.csv"))
    }

    fn ensure_dirs(&self) -> Result<()> {
        for d in [
            self.configdir(),
            self.datadir(),
            self.logsdir(),
            self.scan_results_dir(),
            self.crackedpwddir(),
            self.datastolendir(),
            self.zombiesdir(),
            self.vulnerabilities_dir(),
            self.dictionarydir(),
            self.root.join("resources/comments"),
            self.root.join("resources/images"),
            self.root.join("resources/fonts"),
            self.root.join("backup/backups"),
            self.root.join("backup/uploads"),
        ] {
            fs::create_dir_all(&d)
                .with_context(|| format!("creating directory {}", d.display()))?;
        }
        Ok(())
    }

    // ---- config ----
    pub fn config(&self) -> BjornConfig {
        self.config.read().unwrap().clone()
    }
    pub fn with_config<T>(&self, f: impl FnOnce(&BjornConfig) -> T) -> T {
        f(&self.config.read().unwrap())
    }
    pub fn set_config(&self, c: BjornConfig) {
        *self.config.write().unwrap() = c;
    }

    pub fn load_config(&self) -> Result<BjornConfig> {
        let path = self.shared_config_json();
        if path.exists() {
            let txt =
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            let cfg: BjornConfig = serde_json::from_str(&txt)
                .with_context(|| format!("parsing {}", path.display()))?;
            Ok(cfg)
        } else {
            Ok(BjornConfig::default())
        }
    }

    pub fn save_config(&self) -> Result<()> {
        let cfg = self.config.read().unwrap();
        let txt = serde_json::to_string_pretty(&*cfg)?;
        fs::write(self.shared_config_json(), txt).context("writing shared_config.json")?;
        Ok(())
    }

    /// Parity with `get_raspberry_mac`: first MAC from wlan0, else eth0,
    /// via sysfs. None when neither exists (macOS dev boxes, containers).
    pub fn local_mac(&self) -> Option<String> {
        for iface in ["wlan0", "eth0"] {
            let p = format!("/sys/class/net/{iface}/address");
            if let Ok(s) = fs::read_to_string(&p) {
                let s = s.trim().to_lowercase();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        None
    }

    /// Parity with `update_mac_blacklist` (no save inside; caller saves).
    pub fn add_local_mac_to_blacklist(&self) -> Result<()> {
        if let Some(mac) = self.local_mac() {
            let mut cfg = self.config.write().unwrap();
            if !cfg.mac_scan_blacklist.iter().any(|m| m == &mac) {
                cfg.mac_scan_blacklist.push(mac);
                tracing::info!("Added local MAC address to blacklist");
            }
        } else {
            tracing::warn!("Could not add local MAC to blacklist: not found");
        }
        Ok(())
    }

    // ---- generated files (parity) ----
    /// Writes `config/actions.json` from the compile-time registry
    /// (replaces Python's dynamic import of `actions/*.py` module attrs).
    pub fn write_actions_json(&self) -> Result<()> {
        let json = crate::registry::actions_json_value();
        fs::write(self.actions_file(), serde_json::to_string_pretty(&json)?)
            .context("writing actions.json")?;
        Ok(())
    }

    /// Creates `netkb.csv` with parity headers if missing:
    /// MAC Address, IPs, Hostnames, Alive, Ports + one column per action.
    pub fn init_netkb(&self) -> Result<()> {
        let path = self.netkbfile();
        if path.exists() {
            return Ok(());
        }
        let headers = crate::registry::netkb_headers();
        let mut w = csv::WriterBuilder::new().from_path(&path)?;
        w.write_record(&headers)?;
        Ok(())
    }

    /// Creates `livestatus.csv` with the parity header row (parity with
    /// `create_livestatusfile`).
    pub fn init_livestatus(&self) -> Result<()> {
        let path = self.livestatusfile();
        if path.exists() {
            return Ok(());
        }
        let mut w = csv::Writer::from_path(&path)?;
        w.write_record([
            "Total Open Ports",
            "Alive Hosts Count",
            "All Known Hosts Count",
            "Vulnerabilities Count",
        ])?;
        w.write_record(["0", "0", "0", "0"])?;
        Ok(())
    }

    /// Writes minimal default dictionaries when the user has none, so
    /// bruteforce actions can run out of the box (Python shipped none and
    /// simply failed; documented deviation — user files always win).
    pub fn init_default_dictionaries(&self) -> Result<()> {
        if !self.usersfile().exists() {
            fs::write(
                self.usersfile(),
                "root\nadmin\npi\nbjorn\ntony\nuser\nubuntu\noracle\npostgres\nmysql\nguest\n",
            )?;
        }
        if !self.passwordsfile().exists() {
            fs::write(
                self.passwordsfile(),
                "root\nadmin\npassword\npi\nbjorn\ntony\n123456\nubuntu\npostgres\nmysql\nguest\nchangeme\n",
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_state(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("bjorn-core-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn defaults_match_python_shared_py() {
        let c = BjornConfig::default();
        assert_eq!(c.scan_interval, 180);
        assert_eq!(c.scan_vuln_interval, 900);
        assert_eq!(c.failed_retry_delay, 600);
        assert_eq!(c.success_retry_delay, 900);
        assert_eq!(c.portlist.len(), 40);
        assert_eq!(c.portlist[0], 20);
        assert_eq!(c.epd_type, "epd2in13_V4");
        assert!(c.retry_failed_actions);
        assert!(!c.retry_success_actions);
        assert_eq!(c.steal_file_extensions, vec![".bjorn", ".hack", ".flag"]);
    }

    #[test]
    fn config_roundtrip_and_partial_merge() {
        let dir = tmp_state("roundtrip");
        let sd = SharedData::new(&dir).unwrap();
        // partial file: only two keys — rest must keep defaults (parity
        // with Python's dict.update semantics)
        fs::write(
            dir.join("config/shared_config.json"),
            r#"{"scan_interval": 42, "epd_type": "epd2in7"}"#,
        )
        .unwrap();
        let reloaded = sd.load_config().unwrap();
        assert_eq!(reloaded.scan_interval, 42);
        assert_eq!(reloaded.epd_type, "epd2in7");
        assert_eq!(reloaded.failed_retry_delay, 600); // default kept
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unknown_keys_in_old_config_are_ignored() {
        let dir = tmp_state("unknown-keys");
        fs::create_dir_all(dir.join("config")).unwrap();
        fs::write(
            dir.join("config/shared_config.json"),
            r#"{"__title_Bjorn__": "Settings", "scan_interval": 7}"#,
        )
        .unwrap();
        let sd = SharedData::new(&dir).unwrap();
        assert_eq!(sd.config().scan_interval, 7);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn new_creates_full_directory_tree() {
        let dir = tmp_state("tree");
        let sd = SharedData::new(&dir).unwrap();
        for p in [
            sd.configdir(),
            sd.datadir(),
            sd.logsdir(),
            sd.crackedpwddir(),
            sd.datastolendir(),
            sd.vulnerabilities_dir(),
            sd.dictionarydir(),
            sd.comments_file().parent().unwrap().to_path_buf(),
        ] {
            assert!(p.is_dir(), "missing {}", p.display());
        }
        assert!(sd.shared_config_json().exists());
        assert!(sd.actions_file().exists());
        assert!(sd.netkbfile().exists());
        assert!(sd.livestatusfile().exists());
        assert!(sd.usersfile().exists());
        assert!(sd.passwordsfile().exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn netkb_headers_include_every_action_column() {
        let dir = tmp_state("headers");
        let sd = SharedData::new(&dir).unwrap();
        let mut r = csv::Reader::from_path(sd.netkbfile()).unwrap();
        let h: Vec<String> = r.headers().unwrap().iter().map(|s| s.to_string()).collect();
        let base: Vec<&str> = h.iter().take(5).map(|s| s.as_str()).collect();
        assert_eq!(base, ["MAC Address", "IPs", "Hostnames", "Alive", "Ports"]);
        for spec in crate::registry::ACTIONS {
            assert!(
                h.contains(&spec.b_class.to_string()),
                "missing column {}",
                spec.b_class
            );
        }
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn runtime_state_get_set() {
        let rt = RuntimeState::default();
        rt.set_orch_status("SCAN");
        assert_eq!(rt.get_orch_status(), "SCAN");
        rt.set_status_text2("192.168.1.1");
        assert_eq!(rt.get_status_text2(), "192.168.1.1");
        rt.update_counters(|c| c.targetnbr = 3);
        assert_eq!(rt.snapshot_counters().targetnbr, 3);
    }
}
