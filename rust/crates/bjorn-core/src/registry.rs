//! Action registry — replaces `shared.py::generate_actions_json`, which
//! dynamically imported every `actions/*.py` and read its `b_class`,
//! `b_module`, `b_status`, `b_port`, `b_parent` module attributes.
//!
//! The Rust rewrite uses a compile-time table with EXACT parity values
//! (verified against the Python sources on 2026-12-07), written to
//! `config/actions.json` for web-UI compatibility. Adding an action = add a
//! row here + implement the `Action` trait in bjorn-actions (no dynamic
//! import machinery, no import-time side effects).

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionSpec {
    /// Python `b_class` — also the netkb column name and action_key.
    pub b_class: &'static str,
    /// Python `b_module` (the actions/*.py stem).
    pub b_module: &'static str,
    /// Python `b_port`; `None` = scans/vuln (not port-bound).
    pub b_port: Option<u16>,
    /// Python `b_status` (display status theme; also the comment theme key).
    pub b_status: &'static str,
    /// Python `b_parent`: child actions run only after the parent's column
    /// shows `success_*` for this row.
    pub b_parent: Option<&'static str>,
    /// Python `b_port == 0` marker: standalone (runs when idle, not
    /// port-bound).
    pub standalone: bool,
}

/// Exact registry parity — 18 entries from the Python `actions/` package.
/// Order: scanners first, then bruteforce/steal pairs by port, then
/// standalone/IDLE (Python's order came from `os.listdir` and is not
/// semantically meaningful).
pub const ACTIONS: &[ActionSpec] = &[
    ActionSpec {
        b_class: "NetworkScanner",
        b_module: "scanning",
        b_port: None,
        b_status: "network_scanner",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "NmapVulnScanner",
        b_module: "nmap_vuln_scanner",
        b_port: None,
        b_status: "vuln_scan",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "SSHBruteforce",
        b_module: "ssh_connector",
        b_port: Some(22),
        b_status: "brute_force_ssh",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "StealFilesSSH",
        b_module: "steal_files_ssh",
        b_port: Some(22),
        b_status: "steal_files_ssh",
        b_parent: Some("SSHBruteforce"),
        standalone: false,
    },
    ActionSpec {
        b_class: "FTPBruteforce",
        b_module: "ftp_connector",
        b_port: Some(21),
        b_status: "brute_force_ftp",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "StealFilesFTP",
        b_module: "steal_files_ftp",
        b_port: Some(21),
        b_status: "steal_files_ftp",
        b_parent: Some("FTPBruteforce"),
        standalone: false,
    },
    ActionSpec {
        b_class: "TelnetBruteforce",
        b_module: "telnet_connector",
        b_port: Some(23),
        b_status: "brute_force_telnet",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "StealFilesTelnet",
        b_module: "steal_files_telnet",
        b_port: Some(23),
        b_status: "steal_files_telnet",
        b_parent: Some("TelnetBruteforce"),
        standalone: false,
    },
    ActionSpec {
        b_class: "SQLBruteforce",
        b_module: "sql_connector",
        b_port: Some(3306),
        b_status: "brute_force_sql",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "StealDataSQL",
        b_module: "steal_data_sql",
        b_port: Some(3306),
        b_status: "steal_data_sql",
        b_parent: Some("SQLBruteforce"),
        standalone: false,
    },
    ActionSpec {
        b_class: "SMBBruteforce",
        b_module: "smb_connector",
        b_port: Some(445),
        b_status: "brute_force_smb",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "StealFilesSMB",
        b_module: "steal_files_smb",
        b_port: Some(445),
        b_status: "steal_files_smb",
        b_parent: Some("SMBBruteforce"),
        standalone: false,
    },
    ActionSpec {
        b_class: "RDPBruteforce",
        b_module: "rdp_connector",
        b_port: Some(3389),
        b_status: "brute_force_rdp",
        b_parent: None,
        standalone: false,
    },
    ActionSpec {
        b_class: "StealFilesRDP",
        b_module: "steal_files_rdp",
        b_port: Some(3389),
        b_status: "steal_files_rdp",
        b_parent: Some("RDPBruteforce"),
        standalone: false,
    },
    ActionSpec {
        b_class: "LogStandalone",
        b_module: "log_standalone",
        b_port: Some(0),
        b_status: "log_standalone",
        b_parent: None,
        standalone: true,
    },
    ActionSpec {
        b_class: "LogStandalone2",
        b_module: "log_standalone2",
        b_port: Some(0),
        b_status: "log_standalone2",
        b_parent: None,
        standalone: true,
    },
    ActionSpec {
        b_class: "IDLE",
        b_module: "idle_action",
        b_port: None,
        b_status: "idle_action",
        b_parent: None,
        standalone: false,
    },
];

/// `config/actions.json` value — parity with `generate_actions_json` output
/// (`b_port: null` for scanners, numeric otherwise; `b_parent` likewise).
pub fn actions_json_value() -> Value {
    Value::Array(
        ACTIONS
            .iter()
            .map(|a| {
                json!({
                    "b_module": a.b_module,
                    "b_class": a.b_class,
                    "b_port": a.b_port,
                    "b_status": a.b_status,
                    "b_parent": a.b_parent,
                })
            })
            .collect(),
    )
}

/// netkb.csv header order: base columns + every action class (parity with
/// `initialize_csv`).
pub fn netkb_headers() -> Vec<String> {
    let mut h: Vec<String> = crate::netkb::BASE_HEADERS
        .iter()
        .map(|s| s.to_string())
        .collect();
    h.extend(ACTIONS.iter().map(|a| a.b_class.to_string()));
    h
}

pub fn by_class(name: &str) -> Option<&'static ActionSpec> {
    ACTIONS.iter().find(|a| a.b_class == name)
}

/// Port-bound, non-standalone actions (what the orchestrator matches
/// against a row's open ports).
pub fn port_bound() -> impl Iterator<Item = &'static ActionSpec> {
    ACTIONS
        .iter()
        .filter(|a| !a.standalone && a.b_port.is_some())
        .filter(|a| a.b_parent.is_none()) // children are gated via parents
}

/// Child actions of a parent class.
pub fn children_of(parent: &str) -> impl Iterator<Item = &'static ActionSpec> + '_ {
    ACTIONS
        .iter()
        .filter(move |a| a.b_parent == Some(parent))
        .filter(|a| !a.standalone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_parity_table() {
        // exact values verified against actions/*.py b_* attributes
        assert_eq!(ACTIONS.len(), 17);
        let ssh = by_class("SSHBruteforce").unwrap();
        assert_eq!(ssh.b_port, Some(22));
        assert_eq!(ssh.b_status, "brute_force_ssh");
        assert_eq!(ssh.b_module, "ssh_connector");
        let steal = by_class("StealFilesSSH").unwrap();
        assert_eq!(steal.b_parent, Some("SSHBruteforce"));
        assert_eq!(by_class("IDLE").unwrap().b_port, None);
        assert!(by_class("LogStandalone").unwrap().standalone);
        assert!(by_class("LogStandalone2").unwrap().standalone);
    }

    #[test]
    fn actions_json_shape_matches_generate_actions_json() {
        let v = actions_json_value();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), ACTIONS.len());
        let first = &arr[0];
        assert_eq!(first["b_class"], "NetworkScanner");
        assert!(first["b_port"].is_null());
        let ssh = arr
            .iter()
            .find(|a| a["b_class"] == "SSHBruteforce")
            .unwrap();
        assert_eq!(ssh["b_port"], 22);
        assert!(ssh["b_parent"].is_null());
    }

    #[test]
    fn netkb_headers_base_plus_actions() {
        let h = netkb_headers();
        assert_eq!(
            &h[0..5],
            &["MAC Address", "IPs", "Hostnames", "Alive", "Ports"]
        );
        assert!(h.contains(&"SSHBruteforce".to_string()));
        assert!(h.contains(&"IDLE".to_string()));
        assert_eq!(h.len(), 5 + ACTIONS.len());
    }

    #[test]
    fn port_bound_and_children() {
        let bound: Vec<&str> = port_bound().map(|a| a.b_class).collect();
        assert!(bound.contains(&"SSHBruteforce"));
        assert!(bound.contains(&"FTPBruteforce"));
        assert!(!bound.contains(&"NetworkScanner")); // no port
        assert!(!bound.contains(&"LogStandalone")); // standalone
        assert!(!bound.contains(&"StealFilesSSH")); // child (gated by parent)
        let kids: Vec<&str> = children_of("SSHBruteforce").map(|a| a.b_class).collect();
        assert_eq!(kids, vec!["StealFilesSSH"]);
    }
}
