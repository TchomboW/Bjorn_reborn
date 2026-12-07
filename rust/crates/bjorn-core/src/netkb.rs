//! netkb.csv state model — parity with the CSV knowledge base in
//! `utils/shared.py` (`read_data`/`write_data`/`initialize_csv`) and the
//! status-timestamp format used by `orchestrator.py`.
//!
//! Row schema (header order): `MAC Address, IPs, Hostnames, Alive, Ports`
//! followed by one column per registered action (`b_class` name). Cell
//! values: IPs/Hostnames/Ports are `;`-joined; Alive is `1`/`0`; action
//! columns hold `""`, `success_<YYYYMMDD>_<HHMMSS>` or
//! `failed_<YYYYMMDD>_<HHMMSS>` (exact orchestrator.py format — parsed
//! back with `split('_')[1] + "_" + split('_')[2]` there).

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};

use crate::registry;

pub const BASE_HEADERS: &[&str] = &["MAC Address", "IPs", "Hostnames", "Alive", "Ports"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetkbRow {
    pub mac: String,
    pub ips: Vec<String>,
    pub hostnames: Vec<String>,
    pub alive: bool,
    pub ports: Vec<u16>,
    /// action `b_class` -> status cell (`""`, `success_...`, `failed_...`)
    pub actions: BTreeMap<String, String>,
}

impl NetkbRow {
    pub fn from_record(headers: &[String], rec: &csv::StringRecord) -> Result<Self> {
        let get = |name: &str| -> String {
            headers
                .iter()
                .position(|h| h == name)
                .and_then(|i| rec.get(i))
                .unwrap_or("")
                .to_string()
        };
        let split = |s: &str| -> Vec<String> {
            if s.is_empty() {
                Vec::new()
            } else {
                s.split(';').map(|x| x.to_string()).collect()
            }
        };
        let mut actions = BTreeMap::new();
        for h in headers {
            if !BASE_HEADERS.contains(&h.as_str()) {
                let v = get(h);
                if !v.is_empty() {
                    actions.insert(h.clone(), v);
                }
            }
        }
        Ok(Self {
            mac: get("MAC Address"),
            ips: split(&get("IPs")),
            hostnames: split(&get("Hostnames")),
            alive: get("Alive") == "1",
            ports: split(&get("Ports"))
                .iter()
                .filter_map(|p| p.parse::<u16>().ok())
                .collect(),
            actions,
        })
    }

    pub fn to_record(&self, headers: &[String]) -> Vec<String> {
        let join = |v: &[String]| v.join(";");
        let ports: Vec<String> = self.ports.iter().map(|p| p.to_string()).collect();
        BASE_HEADERS
            .iter()
            .map(|h| match *h {
                "MAC Address" => self.mac.clone(),
                "IPs" => join(&self.ips),
                "Hostnames" => join(&self.hostnames),
                "Alive" => if self.alive { "1" } else { "0" }.to_string(),
                "Ports" => ports.join(";"),
                _ => String::new(),
            })
            .chain(
                headers[BASE_HEADERS.len()..]
                    .iter()
                    .map(|h| self.actions.get(h).cloned().unwrap_or_default()),
            )
            .collect()
    }
}

/// Reads netkb.csv (headers + rows). Missing file → empty state with the
/// registry's default headers.
pub fn read_netkb(path: &Path) -> Result<(Vec<String>, Vec<NetkbRow>)> {
    if !path.exists() {
        return Ok((registry::netkb_headers(), Vec::new()));
    }
    let mut r = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_path(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let headers: Vec<String> = r
        .headers()
        .context("netkb.csv has no header row")?
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut rows = Vec::new();
    for rec in r.records() {
        let rec = rec?;
        rows.push(NetkbRow::from_record(&headers, &rec)?);
    }
    Ok((headers, rows))
}

/// Writes netkb.csv atomically-ish (write + rename) preserving header order.
pub fn write_netkb(path: &Path, headers: &[String], rows: &[NetkbRow]) -> Result<()> {
    let tmp = path.with_extension("csv.tmp");
    {
        let mut w = csv::WriterBuilder::new().from_path(&tmp)?;
        w.write_record(headers)?;
        for row in rows {
            w.write_record(row.to_record(headers))?;
        }
    }
    std::fs::rename(&tmp, path).context("replacing netkb.csv")?;
    Ok(())
}

/// Parity with `SharedData::write_data`'s merge:
/// - header evolution: base + every registry action column, appended to any
///   extra columns already present (never drops user columns)
/// - rows merge by MAC; incoming non-empty values overwrite existing ones,
///   empty values never clobber (mirrors Python's `if value:` guard)
/// - unknown MACs are appended
pub fn merge_rows(
    existing_headers: &[String],
    existing: &[NetkbRow],
    incoming: &[NetkbRow],
) -> (Vec<String>, Vec<NetkbRow>) {
    // headers: existing first (parity: missing appended after), then any
    // registry columns not yet present
    let mut headers = existing_headers.to_vec();
    for h in registry::netkb_headers() {
        if !headers.contains(&h) {
            headers.push(h);
        }
    }
    let mut by_mac: BTreeMap<String, NetkbRow> = BTreeMap::new();
    for row in existing {
        by_mac.insert(row.mac.clone(), row.clone());
    }
    for row in incoming {
        let entry = by_mac.entry(row.mac.clone()).or_default();
        if !row.ips.is_empty() {
            entry.ips = row.ips.clone();
        }
        if !row.hostnames.is_empty() {
            entry.hostnames = row.hostnames.clone();
        }
        if row.alive {
            entry.alive = true;
        }
        if !row.ports.is_empty() {
            entry.ports = row.ports.clone();
        }
        for (k, v) in &row.actions {
            if !v.is_empty() {
                entry.actions.insert(k.clone(), v.clone());
            }
        }
    }
    (headers, by_mac.into_values().collect())
}

// ---- orchestrator status-cell format ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionStatus {
    Success,
    Failed,
}

/// `f'success_{timestamp}'` with timestamp = `%Y%m%d_%H%M%S` local time
/// (exact parity with orchestrator.py).
pub fn status_cell(status: ActionStatus, when: DateTime<Local>) -> String {
    let prefix = match status {
        ActionStatus::Success => "success",
        ActionStatus::Failed => "failed",
    };
    format!("{prefix}_{}", when.format("%Y%m%d_%H%M%S"))
}

pub fn now_cell(status: ActionStatus) -> String {
    status_cell(status, Local::now())
}

/// Parses `success_20261207_153000` → (Success, datetime). Parity with the
/// orchestrator's `split('_')[1] + "_" + split('_')[2]` + strptime, but
/// total: `None` for empty/malformed cells.
pub fn parse_status_cell(cell: &str) -> Option<(ActionStatus, DateTime<Local>)> {
    let (status, rest) = cell
        .strip_prefix("success_")
        .map(|r| (ActionStatus::Success, r))
        .or_else(|| {
            cell.strip_prefix("failed_")
                .map(|r| (ActionStatus::Failed, r))
        })?;
    let naive = NaiveDateTime::parse_from_str(rest, "%Y%m%d_%H%M%S").ok()?;
    Some((status, Local.from_local_datetime(&naive).single()?))
}

/// The orchestrator's retry gate, as a pure function (parity with
/// orchestrator.py lines 147-166 / 212-231):
/// - cell empty or unparseable → run
/// - Success cell + `!retry_success_actions` → skip
/// - Success cell within `success_retry_delay` → skip (returns remaining secs)
/// - Failed cell + `!retry_failed_actions` → skip
/// - Failed cell within `failed_retry_delay` → skip (returns remaining secs)
/// - otherwise → run
pub fn gate_decision(
    cell: &str,
    now: DateTime<Local>,
    retry_success: bool,
    retry_failed: bool,
    success_delay: u64,
    failed_delay: u64,
) -> GateDecision {
    let Some((status, last)) = parse_status_cell(cell) else {
        return GateDecision::Run;
    };
    match status {
        ActionStatus::Success if !retry_success => {
            return GateDecision::Skip("success-retry-disabled");
        }
        ActionStatus::Failed if !retry_failed => {
            return GateDecision::Skip("failed-retry-disabled");
        }
        _ => {}
    }
    let delay = match status {
        ActionStatus::Success => success_delay,
        ActionStatus::Failed => failed_delay,
    };
    if delay == 0 {
        return GateDecision::Run;
    }
    let next = last + chrono::Duration::try_seconds(delay as i64).unwrap_or_default();
    if now < next {
        GateDecision::SkipWaits((next - now).num_seconds().max(0) as u64)
    } else {
        GateDecision::Run
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Run,
    Skip(&'static str),
    SkipWaits(u64),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers() -> Vec<String> {
        registry::netkb_headers()
    }

    #[test]
    fn status_cell_format_matches_python() {
        let when = Local
            .with_ymd_and_hms(2026, 12, 7, 15, 30, 0)
            .single()
            .unwrap();
        assert_eq!(
            status_cell(ActionStatus::Success, when),
            "success_20261207_153000"
        );
        assert_eq!(
            status_cell(ActionStatus::Failed, when),
            "failed_20261207_153000"
        );
    }

    #[test]
    fn parse_roundtrip_and_python_split_parity() {
        let cell = "success_20261207_153000";
        let (st, dt) = parse_status_cell(cell).unwrap();
        assert_eq!(st, ActionStatus::Success);
        assert_eq!(dt.format("%Y%m%d_%H%M%S").to_string(), "20261207_153000");
        // Python's exact parse: split('_')[1] + "_" + split('_')[2]
        let parts: Vec<&str> = cell.split('_').collect();
        assert_eq!(format!("{}_{}", parts[1], parts[2]), "20261207_153000");
        assert!(parse_status_cell("").is_none());
        assert!(parse_status_cell("garbage").is_none());
        assert!(parse_status_cell("success_notime").is_none());
    }

    #[test]
    fn csv_roundtrip_preserves_rows() {
        let dir = std::env::temp_dir().join(format!("bjorn-netkb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("netkb.csv");
        let h = headers();
        let mut actions = BTreeMap::new();
        actions.insert(
            "SSHBruteforce".to_string(),
            "success_20261207_153000".to_string(),
        );
        let rows = vec![NetkbRow {
            mac: "aa:bb:cc:dd:ee:ff".into(),
            ips: vec!["192.168.1.50".into()],
            hostnames: vec!["printer".into()],
            alive: true,
            ports: vec![22, 80, 443],
            actions,
        }];
        write_netkb(&path, &h, &rows).unwrap();
        let (h2, rows2) = read_netkb(&path).unwrap();
        assert_eq!(h, h2);
        assert_eq!(rows, rows2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merge_is_mac_keyed_and_truthy_guarded() {
        let h = headers();
        let mut existing = NetkbRow {
            mac: "aa".into(),
            ips: vec!["10.0.0.1".into()],
            hostnames: vec!["old".into()],
            alive: true,
            ports: vec![22],
            actions: BTreeMap::new(),
        };
        existing
            .actions
            .insert("SSHBruteforce".into(), "success_20260101_000000".into());
        let incoming = vec![
            // same MAC: only IPs update; empty fields must NOT clobber
            NetkbRow {
                mac: "aa".into(),
                ips: vec!["10.0.0.2".into()],
                ..Default::default()
            },
            // new MAC appended
            NetkbRow {
                mac: "bb".into(),
                ips: vec!["10.0.0.3".into()],
                alive: true,
                ..Default::default()
            },
        ];
        let (h2, merged) = merge_rows(&h, &[existing], &incoming);
        assert_eq!(h2, h);
        assert_eq!(merged.len(), 2);
        let aa = merged.iter().find(|r| r.mac == "aa").unwrap();
        assert_eq!(aa.ips, vec!["10.0.0.2"]);
        assert_eq!(aa.hostnames, vec!["old"]); // preserved (empty didn't clobber)
        assert_eq!(aa.ports, vec![22]);
        assert_eq!(
            aa.actions.get("SSHBruteforce").unwrap(),
            "success_20260101_000000"
        );
    }

    #[test]
    fn gate_decisions_match_orchestrator_rules() {
        let now = Local
            .with_ymd_and_hms(2026, 12, 7, 12, 0, 0)
            .single()
            .unwrap();
        // empty → run
        assert_eq!(
            gate_decision("", now, false, true, 900, 600),
            GateDecision::Run
        );
        // recent success, retry_success disabled → skip
        let cell = "success_20261207_115900";
        assert_eq!(
            gate_decision(cell, now, false, true, 900, 600),
            GateDecision::Skip("success-retry-disabled")
        );
        // recent success, retry enabled, within delay → waits
        assert_eq!(
            gate_decision(cell, now, true, true, 900, 600),
            GateDecision::SkipWaits(840) // 900 - 60 elapsed... 11:59 -> 12:00 = 60s, 900-60=840
        );
        // old success beyond delay → run
        let old = "success_20261207_090000";
        assert_eq!(
            gate_decision(old, now, true, true, 900, 600),
            GateDecision::Run
        );
        // recent failed, retry_failed disabled → skip
        let fcell = "failed_20261207_115900";
        assert_eq!(
            gate_decision(fcell, now, true, false, 900, 600),
            GateDecision::Skip("failed-retry-disabled")
        );
        // recent failed within delay → waits
        assert_eq!(
            gate_decision(fcell, now, true, true, 900, 600),
            GateDecision::SkipWaits(540)
        );
    }
}
