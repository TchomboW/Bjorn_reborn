//! bjorn-scanner — network discovery + knowledge-base updates + vuln scans.
//!
//! Replaces `actions/scanning.py` (nmap -sn + getmac + threaded port scan)
//! and `actions/nmap_vuln_scanner.py`.
//!
//! Better-than-Python (documented deviations):
//! - liveness + port discovery in ONE async sweep (tokio TCP connects with
//!   per-probe timeout) instead of nmap -sn followed by a second threaded
//!   scan — no nmap binary required for basic discovery, and far faster
//!   (512 concurrent probes vs Python's semaphore of 8)
//! - ping fallback (`ping -c1 -W1`) identifies alive hosts with no open
//!   ports in the sweep list (nmap -sn's ICMP/ARP coverage equivalent)
//! - MAC from `ip neigh` (ARP cache, warm after the sweep) instead of the
//!   getmac package's 5x-retry ARP calls
//! - vuln scanning keeps the exact nmap invocation + parser parity but
//!   degrades gracefully when the nmap binary is absent

pub mod discovery;
pub mod netkb_update;
pub mod vuln;

use std::sync::Arc;

use anyhow::Result;
use bjorn_core::config::SharedData;

pub use discovery::{discover_network, local_network, DiscoveredHost};
pub use netkb_update::update_netkb_from_discovery;

/// Outcome of one discovery pass (feeds livestatus.csv + counters).
#[derive(Debug, Clone, Default)]
pub struct ScanSummary {
    pub network: String,
    pub hosts_seen: usize,
    pub hosts_alive: usize,
    pub ports_open: usize,
    pub netkb_rows: usize,
}

/// Full discovery pass: sweep the local network, enrich (MAC/hostname),
/// merge into netkb.csv, refresh livestatus.csv and runtime counters.
/// Parity entry point: `NetworkScanner.start()` + `update_netkb` +
/// `LiveStatusUpdater` from scanning.py, in one typed pipeline.
pub async fn run_discovery(shared: Arc<SharedData>) -> Result<ScanSummary> {
    let cfg = shared.config();
    let (iface, net) = local_network().await?;
    tracing::info!("Discovery on {iface}: {}/{}", net.0, net.1);
    let discovered = discover_network(
        &net,
        &cfg.portlist,
        cfg.scan_concurrency,
        cfg.connect_timeout_ms,
        cfg.blacklistcheck,
        &cfg.mac_scan_blacklist,
        &cfg.ip_scan_blacklist,
    )
    .await?;

    let mut summary = update_netkb_from_discovery(shared.clone(), discovered).await?;
    summary.network = format!("{}/{}", net.0, net.1);
    Ok(summary)
}
