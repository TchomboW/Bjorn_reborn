//! Vulnerability scanning — parity with `actions/nmap_vuln_scanner.py`:
//! same nmap invocation (`<aggressivity> -sV --script vulners.nse -p
//! <ports> <ip>`), same line parser, same per-host result files and final
//! summary aggregation.
//!
//! Deviations (documented):
//! - graceful degradation when the nmap binary is absent (Python raised)
//! - `update_summary_file` actually appends (the Python original had a
//!   `pass` where the new row should go — a latent bug; parity-of-intent
//!   here, dedup by (IP, MAC) keeping the last, as the Python code intended)

use std::path::Path;
use std::process::Stdio;

use anyhow::Result;

/// True when an `nmap` binary is runnable.
pub async fn nmap_available() -> bool {
    tokio::process::Command::new("nmap")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Runs the parity nmap vuln scan for one host. `None` when nmap is
/// missing or the run failed (callers treat that as "no vuln data").
pub async fn scan_vulnerabilities(
    ip: &str,
    ports: &[u16],
    aggressivity: &str,
) -> Result<Option<String>> {
    if !nmap_available().await {
        tracing::warn!("nmap not found — vulnerability scan skipped for {ip}");
        return Ok(None);
    }
    if ports.is_empty() {
        return Ok(None);
    }
    let port_s = ports
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let out = tokio::process::Command::new("nmap")
        .arg(aggressivity)
        .args(["-sV", "--script", "vulners.nse", "-p", &port_s, ip])
        .output()
        .await;
    match out {
        Ok(o) => Ok(Some(String::from_utf8_lossy(&o.stdout).to_string())),
        Err(e) => {
            tracing::error!("nmap run failed for {ip}: {e}");
            Ok(None)
        }
    }
}

/// Parity parser (nmap_vuln_scanner.py::parse_vulnerabilities): capture
/// lines containing VULNERABLE / CVE- / *EXPLOIT*; keep capturing while
/// lines are non-empty and don't start with `|_`; join with "; ".
pub fn parse_vulnerabilities(scan_result: &str) -> String {
    let mut vulns: Vec<String> = Vec::new();
    let mut capture = false;
    for line in scan_result.lines() {
        if line.contains("VULNERABLE") || line.contains("CVE-") || line.contains("*EXPLOIT*") {
            capture = true;
        }
        if capture {
            if !line.trim().is_empty() && !line.starts_with("|_") {
                let s = line.trim().to_string();
                if !vulns.contains(&s) {
                    vulns.push(s);
                }
            } else {
                capture = false;
            }
        }
    }
    vulns.join("; ")
}

/// Appends one row to `vulnerability_summary.csv` (creating the header on
/// first write) and dedups by (IP, MAC Address) keeping the last — the
/// parity intent of Python's update_summary_file.
pub fn update_summary_file(
    path: &Path,
    ip: &str,
    hostname: &str,
    mac: &str,
    ports: &str,
    vulns: &str,
) -> Result<()> {
    const HEADER: &str = "IP,Hostname,MAC Address,Ports,Vulnerabilities";
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, format!("{HEADER}\n"))?;
    }
    let text = std::fs::read_to_string(path)?;
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    if lines.is_empty() {
        lines.push(HEADER.to_string());
    }
    // drop earlier rows for the same (IP, MAC) — keep-last dedup
    lines.retain(|l| {
        if l == HEADER {
            return true;
        }
        let mut it = l.split(',');
        let (lip, lmac) = (it.next().unwrap_or(""), {
            let _h = it.next();
            it.next().unwrap_or("")
        });
        !(lip == ip && lmac == mac)
    });
    lines.push(format!("{ip},{hostname},{mac},{ports},{vulns}"));
    std::fs::write(path, lines.join("\n") + "\n")?;
    Ok(())
}

/// Per-host raw scan artifact (parity: `<sanitized mac>_<ip>_vuln_scan.txt`,
/// overwritten each scan).
pub fn save_result_text(dir: &Path, mac: &str, ip: &str, scan_result: &str) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let sanitized = mac.replace(':', "");
    let path = dir.join(format!("{sanitized}_{ip}_vuln_scan.txt"));
    std::fs::write(&path, scan_result)?;
    Ok(())
}

/// Final aggregated summary (parity with save_summary): groups by
/// (IP, Hostname, MAC Address), unions vulnerabilities, writes
/// `final_vulnerability_summary.csv`.
pub fn write_final_summary(summary_csv: &Path, final_path: &Path) -> Result<usize> {
    let text = std::fs::read_to_string(summary_csv)?;
    let mut seen: Vec<(String, String, String, Vec<String>)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if i == 0 || line.trim().is_empty() {
            continue;
        }
        // naive CSV split is fine here: our own writer never embeds commas
        let cols: Vec<&str> = line.split(',').collect();
        if cols.len() < 5 {
            continue;
        }
        let key = (
            cols[0].to_string(),
            cols[1].to_string(),
            cols[2].to_string(),
        );
        let vulns: Vec<String> = cols[4]
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        match seen
            .iter_mut()
            .find(|s| s.0 == key.0 && s.1 == key.1 && s.2 == key.2)
        {
            Some(entry) => {
                for v in vulns {
                    if !entry.3.contains(&v) {
                        entry.3.push(v);
                    }
                }
            }
            None => seen.push((key.0, key.1, key.2, vulns)),
        }
    }
    let mut out = String::from("IP,Hostname,MAC Address,Vulnerabilities\n");
    for (ip, host, mac, vulns) in &seen {
        out.push_str(&format!("{ip},{host},{mac},{}\n", vulns.join("; ")));
    }
    if let Some(dir) = final_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(final_path, out)?;
    Ok(seen.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_NMAP: &str = "Starting Nmap 7.94 ( https://nmap.org ) at 2026-12-07
Nmap scan report for 192.168.1.10
PORT     STATE SERVICE VERSION
22/tcp   open  ssh     OpenSSH 8.2
|_ssh-hostkey: 2048 SHA256:abc
80/tcp   open  http    Apache 2.4.41
| http-vuln: VULNERABLE: CVE-2019-1234 Something bad
|   exp: *EXPLOIT* some exploit
|_other: not a vuln
443/tcp closed https
";

    #[test]
    fn parser_captures_vuln_lines_like_python() {
        let v = parse_vulnerabilities(SAMPLE_NMAP);
        assert!(v.contains("VULNERABLE"));
        assert!(v.contains("CVE-2019-1234"));
        assert!(v.contains("*EXPLOIT*"));
        // the "|_other" line stops capture and is not itself captured
        assert!(!v.contains("not a vuln"));
    }

    #[test]
    fn parser_empty_on_clean_scan() {
        assert_eq!(parse_vulnerabilities("22/tcp open ssh\nnothing here\n"), "");
    }

    #[test]
    fn summary_append_and_dedup() {
        let dir = std::env::temp_dir().join(format!("bjorn-vuln-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("vulnerability_summary.csv");
        update_summary_file(&p, "10.0.0.1", "h1", "aa:bb", "22", "VULN-A").unwrap();
        update_summary_file(&p, "10.0.0.2", "h2", "cc:dd", "80", "VULN-B").unwrap();
        // same IP+MAC again → replaces (keep-last)
        update_summary_file(&p, "10.0.0.1", "h1", "aa:bb", "22", "VULN-A2").unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.lines().count(), 3); // header + 2 rows
        assert!(text.contains("VULN-A2"));
        assert!(!text.contains("VULN-A\n") && !text.contains(",VULN-A,"));
        // final aggregation unions + dedups
        let fin = dir.join("final.csv");
        let n = write_final_summary(&p, &fin).unwrap();
        assert_eq!(n, 2);
        let ftext = std::fs::read_to_string(&fin).unwrap();
        assert!(ftext.starts_with("IP,Hostname,MAC Address,Vulnerabilities"));
        assert!(ftext.contains("10.0.0.1,h1,aa:bb,VULN-A2"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn missing_nmap_degrades_gracefully() {
        // On this dev box nmap may or may not exist; either way the call
        // must not panic and must return Ok.
        let r = scan_vulnerabilities("127.0.0.1", &[22], "-T2")
            .await
            .unwrap();
        if !nmap_available().await {
            assert!(r.is_none());
        }
    }
}
