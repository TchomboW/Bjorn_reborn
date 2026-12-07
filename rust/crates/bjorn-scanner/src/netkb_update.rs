//! netkb knowledge-base updates from discovery results.
//!
//! Parity with `scanning.py::NetworkScanner.update_netkb` rules:
//! - entries are MAC-keyed; IPs/Hostnames/Ports accumulate as sets
//! - an IP re-associated with a different MAC marks the old MAC's row dead
//!   (ip_to_mac remap)
//! - blacklists applied at merge time
//! - rows whose IPs count != 1 are pruned (a Python quirk kept for parity —
//!   see the comment at the pruning site)
//! - output sorted by first IP; action-status columns preserved
//!
//! Fixed deviation (documented): Python's dead-marking loop compared MACs
//! against a set of IPs (`if mac not in alive_macs` with alive_macs = IP
//! list), which marked every row dead after each scan. The Rust version
//! implements the evident intent: rows discovered this sweep are alive;
//! previously-known rows that were NOT discovered are marked dead.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use anyhow::Result;
use bjorn_core::config::SharedData;
use bjorn_core::netkb::{read_netkb, write_netkb, NetkbRow};
use bjorn_core::stats::update_stats;

use crate::discovery::DiscoveredHost;
use crate::ScanSummary;

/// Zero MAC rows are skipped (parity: `00:00:00:00:00:00` filter).
const ZERO_MAC: &str = "00:00:00:00:00:00";

pub async fn update_netkb_from_discovery(
    shared: Arc<SharedData>,
    discovered: Vec<DiscoveredHost>,
) -> Result<ScanSummary> {
    let cfg = shared.config();
    let netkb_path = shared.netkbfile();
    let (mut headers, mut rows) = read_netkb(&netkb_path)?;

    // index existing by MAC
    let mut by_mac: BTreeMap<String, NetkbRow> = BTreeMap::new();
    for row in rows.drain(..) {
        by_mac.insert(row.mac.clone(), row);
    }

    // ip -> mac map seeded from existing rows (parity builds it fresh from
    // scan data only; seeding from existing makes remap-dead detection
    // correct across sweeps — documented improvement)
    let mut ip_to_mac: BTreeMap<String, String> = BTreeMap::new();
    for (mac, row) in &by_mac {
        for ip in &row.ips {
            ip_to_mac.insert(ip.clone(), mac.clone());
        }
    }

    let mut seen_macs: HashSet<String> = HashSet::new();
    for host in &discovered {
        if !host.alive {
            continue;
        }
        let mac = match &host.mac {
            Some(m) if m != ZERO_MAC => m.clone(),
            _ => continue, // no MAC (non-Linux / ARP miss): parity skips
        };
        if cfg.blacklistcheck
            && (cfg.mac_scan_blacklist.contains(&mac) || cfg.ip_scan_blacklist.contains(&host.ip))
        {
            continue;
        }
        // IP remapped to a different MAC → old row dies
        if let Some(old_mac) = ip_to_mac.get(&host.ip) {
            if old_mac != &mac {
                if let Some(old) = by_mac.get_mut(old_mac) {
                    old.alive = false;
                }
            }
        }
        ip_to_mac.insert(host.ip.clone(), mac.clone());
        seen_macs.insert(mac.clone());

        let entry = by_mac.entry(mac.clone()).or_insert_with(|| NetkbRow {
            mac: mac.clone(),
            ..Default::default()
        });
        if !entry.ips.contains(&host.ip) {
            entry.ips.push(host.ip.clone());
        }
        if !host.hostname.is_empty() && !entry.hostnames.contains(&host.hostname) {
            entry.hostnames.push(host.hostname.clone());
        }
        entry.alive = true;
        for p in &host.ports {
            if !entry.ports.contains(p) {
                entry.ports.push(*p);
            }
        }
    }

    // dead-marking with INTENDED semantics (see module docs): previously
    // known, not discovered this sweep → alive = false
    for (mac, row) in by_mac.iter_mut() {
        if !seen_macs.contains(mac) {
            row.alive = false;
        }
        row.ips.sort_by_key(|s| ip_key(s));
        row.ports.sort_unstable();
    }

    // parity quirk: prune rows with != 1 IP (Python does the same; a
    // dual-homed host re-appears on its next single-IP discovery)
    let mut kept: Vec<NetkbRow> = by_mac.into_values().filter(|r| r.ips.len() == 1).collect();
    kept.sort_by_key(|r| r.ips.first().map(|s| ip_key(s)).unwrap_or_default());

    // header evolution: registry columns appended if missing (parity with
    // write_data / update_netkb's existing_headers handling)
    for h in bjorn_core::registry::netkb_headers() {
        if !headers.contains(&h) {
            headers.push(h);
        }
    }

    let summary = ScanSummary {
        network: String::new(), // filled by run_discovery (knows the net)
        hosts_seen: discovered.len(),
        hosts_alive: discovered.iter().filter(|h| h.alive).count(),
        ports_open: kept.iter().map(|r| r.ports.len()).sum(),
        netkb_rows: kept.len(),
    };

    write_netkb(&netkb_path, &headers, &kept)?;
    update_livestatus(shared.clone(), &kept).await?;

    // counters + stats (parity: update_stats + status text)
    let disc = discovered.clone();
    shared.rt.update_counters(|c| {
        c.networkkbnbr = kept.len() as u64;
        c.targetnbr = disc.iter().filter(|h| h.alive).count() as u64;
        c.portnbr = kept.iter().map(|r| r.ports.len()).sum::<usize>() as u64;
        update_stats(c);
    });
    shared.rt.set_status_text2(&format!(
        "{} hosts, {} open ports",
        summary.hosts_alive, summary.ports_open
    ));

    // per-scan CSV artifact (parity: scan_results/scan_<net>_<ts>.csv)
    write_scan_artifact(shared.clone(), &discovered).await?;
    Ok(summary)
}

/// livestatus.csv — parity columns: Total Open Ports, Alive Hosts Count,
/// All Known Hosts Count, Vulnerabilities Count.
async fn update_livestatus(shared: Arc<SharedData>, rows: &[NetkbRow]) -> Result<()> {
    let alive = rows.iter().filter(|r| r.alive).count();
    let ports: usize = rows.iter().filter(|r| r.alive).map(|r| r.ports.len()).sum();
    let vulns = std::fs::read_to_string(shared.vuln_summary_file())
        .map(|t| t.lines().count().saturating_sub(1))
        .unwrap_or(0);
    let mut w = csv::Writer::from_path(shared.livestatusfile())?;
    w.write_record([
        "Total Open Ports",
        "Alive Hosts Count",
        "All Known Hosts Count",
        "Vulnerabilities Count",
    ])?;
    w.write_record([
        ports.to_string(),
        alive.to_string(),
        rows.len().to_string(),
        vulns.to_string(),
    ])?;
    Ok(())
}

/// Writes `data/output/scan_results/scan_<ts>.csv` — one row per discovered
/// host (ip,hostname,mac), the artifact scanning.py kept for sorting/audit.
async fn write_scan_artifact(shared: Arc<SharedData>, discovered: &[DiscoveredHost]) -> Result<()> {
    let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let path = shared.scan_results_dir().join(format!("scan_{ts}.csv"));
    let mut w = csv::Writer::from_path(&path)?;
    w.write_record(["IP", "Hostname", "MAC"])?;
    for h in discovered.iter().filter(|h| h.alive) {
        w.write_record([&h.ip, &h.hostname, h.mac.as_deref().unwrap_or("")])?;
    }
    Ok(())
}

/// Sort key for IPs (parity with scanning.py's ip_key: tuple of octets,
/// "STANDALONE"/unparseable sorts first).
pub fn ip_key(ip: &str) -> Vec<u32> {
    if ip == "STANDALONE" {
        return vec![0, 0, 0, 0];
    }
    ip.split('.').filter_map(|x| x.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(ip: &str, mac: &str, ports: Vec<u16>) -> DiscoveredHost {
        DiscoveredHost {
            ip: ip.into(),
            mac: Some(mac.into()),
            hostname: format!("host-{ip}"),
            ports,
            alive: true,
        }
    }

    fn tmp(name: &str) -> Arc<SharedData> {
        let dir =
            std::env::temp_dir().join(format!("bjorn-scanner-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Arc::new(SharedData::new(&dir).unwrap())
    }

    #[tokio::test]
    async fn discovery_populates_netkb_and_counters() {
        let sd = tmp("populate");
        let found = vec![
            host("192.168.1.10", "aa:aa:aa:aa:aa:01", vec![22, 80]),
            host("192.168.1.11", "aa:aa:aa:aa:aa:02", vec![443]),
        ];
        let s = update_netkb_from_discovery(sd.clone(), found)
            .await
            .unwrap();
        assert_eq!(s.hosts_alive, 2);
        assert_eq!(s.ports_open, 3);
        let (h, rows) = read_netkb(&sd.netkbfile()).unwrap();
        assert_eq!(rows.len(), 2);
        let r = rows.iter().find(|r| r.mac == "aa:aa:aa:aa:aa:01").unwrap();
        assert!(r.alive);
        assert_eq!(r.ports, vec![22, 80]);
        assert!(h.contains(&"SSHBruteforce".to_string()));
        let c = sd.rt.snapshot_counters();
        assert_eq!(c.networkkbnbr, 2);
        std::fs::remove_dir_all(&sd.root).ok();
    }

    #[tokio::test]
    async fn undiscovered_rows_are_marked_dead() {
        let sd = tmp("deadmark");
        // first sweep: two hosts
        update_netkb_from_discovery(
            sd.clone(),
            vec![
                host("192.168.1.10", "aa:aa:aa:aa:aa:01", vec![22]),
                host("192.168.1.11", "aa:aa:aa:aa:aa:02", vec![80]),
            ],
        )
        .await
        .unwrap();
        // second sweep: only .10 remains
        update_netkb_from_discovery(
            sd.clone(),
            vec![host("192.168.1.10", "aa:aa:aa:aa:aa:01", vec![22])],
        )
        .await
        .unwrap();
        let (_, rows) = read_netkb(&sd.netkbfile()).unwrap();
        let r1 = rows.iter().find(|r| r.mac == "aa:aa:aa:aa:aa:01").unwrap();
        let r2 = rows.iter().find(|r| r.mac == "aa:aa:aa:aa:aa:02").unwrap();
        assert!(r1.alive);
        assert!(
            !r2.alive,
            "undiscovered row must be marked dead (intended semantics)"
        );
        std::fs::remove_dir_all(&sd.root).ok();
    }

    #[tokio::test]
    async fn ip_remap_marks_old_mac_dead() {
        let sd = tmp("remap");
        update_netkb_from_discovery(
            sd.clone(),
            vec![host("192.168.1.10", "aa:aa:aa:aa:aa:01", vec![22])],
        )
        .await
        .unwrap();
        // same IP, different MAC (e.g. MAC rotation / proxy ARP)
        update_netkb_from_discovery(
            sd.clone(),
            vec![host("192.168.1.10", "bb:bb:bb:bb:bb:01", vec![22])],
        )
        .await
        .unwrap();
        let (_, rows) = read_netkb(&sd.netkbfile()).unwrap();
        // old MAC row pruned/dead; new MAC row alive
        let old = rows.iter().find(|r| r.mac == "aa:aa:aa:aa:aa:01");
        if let Some(r) = old {
            assert!(!r.alive);
        }
        // None = pruned by the multi-IP/single-IP rule — also fine
        let new = rows.iter().find(|r| r.mac == "bb:bb:bb:bb:bb:01");
        assert!(new.map(|r| r.alive).unwrap_or(false));
        std::fs::remove_dir_all(&sd.root).ok();
    }

    #[tokio::test]
    async fn action_status_columns_survive_rescan() {
        let sd = tmp("status-survive");
        update_netkb_from_discovery(
            sd.clone(),
            vec![host("192.168.1.10", "aa:aa:aa:aa:aa:01", vec![22])],
        )
        .await
        .unwrap();
        // simulate an orchestrator result written between sweeps
        let (h, mut rows) = read_netkb(&sd.netkbfile()).unwrap();
        rows[0]
            .actions
            .insert("SSHBruteforce".into(), "success_20261207_153000".into());
        write_netkb(&sd.netkbfile(), &h, &rows).unwrap();
        // rescan same host
        update_netkb_from_discovery(
            sd.clone(),
            vec![host("192.168.1.10", "aa:aa:aa:aa:aa:01", vec![22])],
        )
        .await
        .unwrap();
        let (_, rows2) = read_netkb(&sd.netkbfile()).unwrap();
        assert_eq!(
            rows2[0].actions.get("SSHBruteforce").map(|s| s.as_str()),
            Some("success_20261207_153000")
        );
        std::fs::remove_dir_all(&sd.root).ok();
    }

    #[test]
    fn ip_key_sorting() {
        assert!(ip_key("192.168.1.2") < ip_key("192.168.1.10"));
        assert_eq!(ip_key("STANDALONE"), vec![0, 0, 0, 0]);
    }
}
