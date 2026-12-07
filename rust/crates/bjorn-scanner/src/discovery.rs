//! Network discovery — the pure-Rust replacement for scanning.py's
//! nmap -sn + getmac + PortScanner pipeline.
//!
//! Parsing helpers (`parse_ip_route_default`, `parse_ip_addr_show`,
//! `parse_ip_neigh`, `hosts_in_network`) are pure functions over sample
//! command output so they are unit-testable on any host.

use std::net::Ipv4Addr;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, SemaphorePermit};

/// A host found by the sweep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveredHost {
    pub ip: String,
    pub mac: Option<String>,
    pub hostname: String,
    pub ports: Vec<u16>,
    pub alive: bool,
}

/// IPv4 network as (network address, prefix len).
pub type Ipv4Net = (Ipv4Addr, u32);

// ---- pure parsers (unit-tested) ----

/// Parses `ip route show default` → default-route interface name.
/// Sample: `default via 192.168.1.1 dev wlp9s0f0 proto dhcp metric 600`
pub fn parse_ip_route_default(out: &str) -> Option<String> {
    for line in out.lines() {
        if !line.starts_with("default") {
            continue;
        }
        let mut it = line.split_whitespace();
        while let Some(tok) = it.next() {
            if tok == "dev" {
                return it.next().map(|s| s.to_string());
            }
        }
    }
    None
}

/// Parses `ip -o -4 addr show` output → (iface, Ipv4Net) for the first
/// non-loopback address. Sample line:
/// `2: wlp9s0f0    inet 192.168.1.136/24 brd 192.168.1.255 scope global dynamic noprefixroute`
pub fn parse_ip_addr_show(out: &str) -> Option<(String, Ipv4Net)> {
    for line in out.lines() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        // `ip -o -4 addr show` format: [<idx>:] <ifname> inet <addr>/<prefix> ...
        // The interface name is the token IMMEDIATELY BEFORE "inet" (trailing
        // ':' trimmed, so both "2: wlp9s0" and "2: wlp9s0:" layouts work).
        for (i, tok) in toks.iter().enumerate() {
            if *tok != "inet" || i == 0 {
                continue;
            }
            let name = toks[i - 1].trim_end_matches(':').to_string();
            if name.is_empty() || name == "lo" {
                break; // loopback or malformed → next line
            }
            let Some(cidr_tok) = toks.get(i + 1) else {
                break;
            };
            let parts: Vec<&str> = cidr_tok.split('/').collect();
            if parts.len() != 2 {
                break;
            }
            let Ok(addr) = parts[0].parse::<Ipv4Addr>() else {
                break; // also filters inet6 rows
            };
            let Ok(prefix) = parts[1].parse::<u32>() else {
                break;
            };
            return Some((name, network_of(addr, prefix)));
        }
    }
    None
}

/// Parses one `ip neigh show <ip>` line → MAC when a valid lladdr exists.
/// Sample: `192.168.1.1 dev wlp9s0f0 lladdr aa:bb:cc:dd:ee:ff REACHABLE`
pub fn parse_ip_neigh(out: &str) -> Option<String> {
    for line in out.lines() {
        let mut it = line.split_whitespace();
        while let Some(tok) = it.next() {
            if tok == "lladdr" {
                if let Some(mac) = it.next() {
                    let mac = mac.to_lowercase();
                    if mac.len() == 17 && mac.matches(':').count() == 5 {
                        return Some(mac);
                    }
                }
            }
        }
    }
    None
}

/// Parses `getent hosts <ip>` output → first hostname token, if any.
/// Sample: `192.168.1.1 router.lan router`
pub fn parse_getent_hosts(out: &str) -> Option<String> {
    out.lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// Network address for (addr, prefix): addr & mask.
pub fn network_of(addr: Ipv4Addr, prefix: u32) -> Ipv4Net {
    let bits = if prefix >= 32 { 32 } else { prefix };
    let mask = if bits == 0 {
        0u32
    } else {
        u32::MAX << (32 - bits)
    };
    (Ipv4Addr::from(u32::from(addr) & mask), bits)
}

/// All usable host addresses in a network (excludes network + broadcast
/// for prefixes < 31; /31 and /32 yield the addresses themselves).
pub fn hosts_in_network(net: Ipv4Net) -> Vec<Ipv4Addr> {
    let (network, prefix) = net;
    let base = u32::from(network);
    let size = 1u32 << (32 - prefix.min(32));
    if size <= 2 {
        return (base..base + size).map(Ipv4Addr::from).collect();
    }
    ((base + 1)..(base + size - 1))
        .map(Ipv4Addr::from)
        .collect()
}

// ---- live OS queries (Linux; degrade to None/empty elsewhere) ----

/// Detects the default-route interface + its IPv4 network (parity with
/// scanning.py's netifaces gateway lookup, via `ip` instead).
/// Async-only by design: callers inside a tokio context must await this —
/// building a nested runtime panics ("Cannot start a runtime from within
/// a runtime"), which the 2026-12-08 live sweep on the ThinkPad caught.
pub async fn local_network() -> Result<(String, Ipv4Net)> {
    let route = tokio::process::Command::new("ip")
        .args(["route", "show", "default"])
        .output()
        .await
        .context("ip route")?;
    let route_out = String::from_utf8_lossy(&route.stdout).to_string();
    let iface = parse_ip_route_default(&route_out).context("no default route interface")?;
    let addr = tokio::process::Command::new("ip")
        .args(["-o", "-4", "addr", "show"])
        .output()
        .await
        .context("ip addr")?;
    let addr_out = String::from_utf8_lossy(&addr.stdout).to_string();
    let (found_iface, net) =
        parse_ip_addr_show(&addr_out).context("no non-loopback IPv4 address")?;
    // prefer the default-route iface's address; fall back to first found
    if found_iface == iface {
        return Ok((iface, net));
    }
    for line in addr_out.lines() {
        if line.contains(&format!(" {iface} ")) || line.contains(&format!("{iface} ")) {
            if let Some((_, net)) = parse_ip_addr_show(line) {
                return Ok((iface, net));
            }
        }
    }
    Ok((found_iface, net))
}

/// MAC from the ARP/neighbour cache (warm after a sweep). `ping` fallback
/// forces an ARP entry for hosts the sweep never touched.
pub async fn mac_for(ip: &str) -> Option<String> {
    if let Some(mac) = neigh_lookup(ip).await {
        return Some(mac);
    }
    let _ = ping_once(ip).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    neigh_lookup(ip).await
}

async fn neigh_lookup(ip: &str) -> Option<String> {
    let out = tokio::process::Command::new("ip")
        .args(["neigh", "show", ip])
        .output()
        .await
        .ok()?;
    parse_ip_neigh(&String::from_utf8_lossy(&out.stdout))
}

async fn hostname_for(ip: &str) -> String {
    let out = tokio::process::Command::new("getent")
        .args(["hosts", ip])
        .output()
        .await;
    match out {
        Ok(o) if o.status.success() => {
            parse_getent_hosts(&String::from_utf8_lossy(&o.stdout)).unwrap_or_default()
        }
        _ => String::new(),
    }
}

async fn ping_once(ip: &str) -> bool {
    let res = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::process::Command::new("ping")
            .args(["-c", "1", "-W", "1", ip])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await;
    matches!(res, Ok(Ok(s)) if s.success())
}

async fn probe_port(ip: &str, port: u16, timeout: Duration, sem: Arc<Semaphore>) -> Option<u16> {
    let _permit: SemaphorePermit<'_> = sem.acquire().await.ok()?;
    let target = format!("{ip}:{port}");
    match tokio::time::timeout(timeout, TcpStream::connect(&target)).await {
        Ok(Ok(_)) => Some(port),
        _ => None,
    }
}

/// Sweeps a network: TCP-probes every (host, port) pair concurrently,
/// pings hosts with no open ports, then enriches with MAC + hostname.
/// Blacklists are applied (parity: `blacklistcheck`, mac/ip scan lists).
pub async fn discover_network(
    net: &Ipv4Net,
    portlist: &[u16],
    concurrency: usize,
    timeout_ms: u64,
    blacklistcheck: bool,
    mac_blacklist: &[String],
    ip_blacklist: &[String],
) -> Result<Vec<DiscoveredHost>> {
    let hosts = hosts_in_network(*net);
    let sem = Arc::new(Semaphore::new(concurrency.max(1)));
    let timeout = Duration::from_millis(timeout_ms.max(50));
    let mut set = tokio::task::JoinSet::new();
    // owned copies: JoinSet futures must be 'static (no borrowed slices)
    let mac_blacklist = mac_blacklist.to_vec();
    let ip_blacklist = ip_blacklist.to_vec();

    for ip in hosts {
        let ip_s = ip.to_string();
        if blacklistcheck && ip_blacklist.iter().any(|b| b == &ip_s) {
            continue;
        }
        let sem = sem.clone();
        let ports = portlist.to_vec();
        let mac_blacklist = mac_blacklist.clone(); // per-task owned copy
        set.spawn(async move {
            let mut open = Vec::new();
            let mut tasks = tokio::task::JoinSet::new();
            for p in ports {
                let sem = sem.clone();
                let ip_s = ip_s.clone();
                tasks.spawn(async move { probe_port(&ip_s, p, timeout, sem).await });
            }
            while let Some(r) = tasks.join_next().await {
                if let Ok(Some(p)) = r {
                    open.push(p);
                }
            }
            let alive = !open.is_empty() || ping_once(&ip_s).await;
            let mac = if alive { mac_for(&ip_s).await } else { None };
            let hostname = if alive {
                hostname_for(&ip_s).await
            } else {
                String::new()
            };
            if let Some(ref m) = mac {
                if blacklistcheck && mac_blacklist.iter().any(|b| b == m) {
                    return None;
                }
            }
            if !alive {
                return None;
            }
            open.sort_unstable();
            Some(DiscoveredHost {
                ip: ip_s,
                mac,
                hostname,
                ports: open,
                alive: true,
            })
        });
    }

    let mut out = Vec::new();
    while let Some(r) = set.join_next().await {
        if let Ok(Some(h)) = r {
            out.push(h);
        }
    }
    // deterministic order by IP (parity: sort_and_write_csv's ip_key sort)
    out.sort_by(|a, b| {
        let ka: Vec<u32> = a.ip.split('.').filter_map(|x| x.parse().ok()).collect();
        let kb: Vec<u32> = b.ip.split('.').filter_map(|x| x.parse().ok()).collect();
        ka.cmp(&kb)
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_route_interface() {
        let out = "default via 192.168.1.1 dev wlp9s0f0 proto dhcp metric 600 \n192.168.1.0/24 dev enp0s3 proto kernel scope link src 192.168.1.5\n";
        assert_eq!(parse_ip_route_default(out).unwrap(), "wlp9s0f0");
        assert!(parse_ip_route_default("nothing here").is_none());
    }

    #[test]
    fn parses_addr_show_skipping_loopback() {
        let out = "1: lo    inet 127.0.0.1/8 scope host lo\n2: wlp9s0f0    inet 192.168.1.136/24 brd 192.168.1.255 scope global dynamic noprefixroute \\    valid_lft forever\n";
        let (iface, (net, prefix)) = parse_ip_addr_show(out).unwrap();
        assert_eq!(iface, "wlp9s0f0");
        assert_eq!(net, Ipv4Addr::new(192, 168, 1, 0));
        assert_eq!(prefix, 24);
    }

    #[test]
    fn parses_neigh_and_getent() {
        let neigh = "192.168.1.1 dev wlp9s0f0 lladdr AA:BB:CC:DD:EE:FF REACHABLE\n";
        assert_eq!(parse_ip_neigh(neigh).unwrap(), "aa:bb:cc:dd:ee:ff");
        assert!(parse_ip_neigh("192.168.1.9 dev x FAILED").is_none());
        assert_eq!(
            parse_getent_hosts("192.168.1.1 router.lan router").unwrap(),
            "router.lan"
        );
        assert!(parse_getent_hosts("").is_none());
    }

    #[test]
    fn network_math_and_host_ranges() {
        assert_eq!(
            network_of(Ipv4Addr::new(192, 168, 1, 136), 24),
            (Ipv4Addr::new(192, 168, 1, 0), 24)
        );
        let hosts = hosts_in_network((Ipv4Addr::new(192, 168, 1, 0), 24));
        assert_eq!(hosts.len(), 254); // .1 .. .254
        assert_eq!(hosts[0], Ipv4Addr::new(192, 168, 1, 1));
        assert_eq!(hosts[253], Ipv4Addr::new(192, 168, 1, 254));
        let h31 = hosts_in_network((Ipv4Addr::new(10, 0, 0, 0), 31));
        assert_eq!(h31.len(), 2);
    }

    #[tokio::test]
    #[ignore] // needs a live LAN; run manually: cargo test -- --ignored
    async fn live_sweep_finds_gateway() {
        // smoke: sweep a /30 around nothing — just proves the API runs
        let out = discover_network(
            &(Ipv4Addr::new(192, 168, 1, 0), 30),
            &[22, 80],
            64,
            300,
            false,
            &[],
            &[],
        )
        .await
        .unwrap();
        assert!(out.len() <= 2);
    }
}
