//! bjorn-engine — CLI entry point for the Rust Bjorn port.
//!
//! Subcommands map onto the ported Python entry points:
//! - `discover` → scanning.py NetworkScanner.start() + update_netkb + LiveStatusUpdater, as ONE async sweep (no nmap needed for basic discovery)
//! - `vuln <ip>` → nmap_vuln_scanner.py single-host scan (degrades cleanly when the nmap binary is absent)
//! - `connectivity` → connectivity.py SmartConnectivityManager report
//! - `brain` → engine.py orchestration loop (topology monitor + telemetry + statistics intelligence)
//! - `status` → netkb.csv summary (parity: display_csv report)
//! - `comment` → comments.py CommentBank picker (EPD/OSD text)
//!
//! Still Python-only (future batches, reserved crates): actions/*
//! (SSH/SMB/FTP/RDP/Telnet/SQL steal + connectors), the EPD display
//! driver, and the livestatus web UI — `bjorn-actions` / `bjorn-web`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};

use bjorn_core::config::SharedData;

#[derive(Parser)]
#[command(
    name = "bjorn-engine",
    version,
    about = "Bjorn network recon engine (Rust port of Bjorn_reborn)"
)]
struct Cli {
    /// State/config directory (parity: the repo's data/ tree)
    #[arg(long, global = true, default_value = "data")]
    dir: PathBuf,
    /// Verbose logging (parity: debug_mode)
    #[arg(long, global = true)]
    debug: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Async network sweep: TCP-probe every host:port, ping fallback,
    /// MAC/hostname enrichment, merge into netkb.csv + livestatus.csv
    Discover,
    /// nmap vulnerability scan of one host (skips cleanly without nmap)
    Vuln {
        /// Target IP address
        ip: String,
    },
    /// Report network interfaces, best path and link telemetry
    Connectivity,
    /// Run the OS-driven orchestration loop (topology + telemetry + intel)
    Brain {
        /// Loop iterations (parity: engine.py main loop tick count)
        #[arg(long, default_value_t = 3)]
        iterations: usize,
    },
    /// Summarize netkb.csv (rows, alive hosts, open ports)
    Status,
    /// Print a comment from the bank (parity: EPD comment picker)
    Comment {
        /// Comment theme (empty = any)
        #[arg(long, default_value = "")]
        theme: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let shared = Arc::new(SharedData::new(&cli.dir)?);
    bjorn_core::logger::init_logging(&shared.logsdir(), cli.debug)?;
    let rt = tokio::runtime::Runtime::new()?;

    match cli.cmd {
        Cmd::Discover => {
            let s = rt.block_on(bjorn_scanner::run_discovery(shared.clone()))?;
            println!("network       : {}", s.network);
            println!("hosts seen    : {}", s.hosts_seen);
            println!("hosts alive   : {}", s.hosts_alive);
            println!("ports open    : {}", s.ports_open);
            println!("netkb rows    : {}", s.netkb_rows);
        }
        Cmd::Vuln { ip } => {
            let cfg = shared.config();
            let res = rt.block_on(bjorn_scanner::vuln::scan_vulnerabilities(
                &ip,
                &cfg.portlist,
                &cfg.nmap_scan_aggressivity,
            ))?;
            match res {
                Some(text) => {
                    print!("{text}");
                    let mac = shared.local_mac().unwrap_or_default();
                    bjorn_scanner::vuln::save_result_text(
                        &shared.scan_results_dir(),
                        &mac,
                        &ip,
                        &text,
                    )?;
                }
                None => {
                    println!("no vulnerability scan performed (nmap absent or no open ports)")
                }
            }
        }
        Cmd::Connectivity => {
            let mut mgr = bjorn_core::connectivity::SmartConnectivityManager::new();
            let paths = mgr.get_all_interfaces();
            println!("{:<20} {:<10} {:>8}", "interface", "type", "priority");
            for p in &paths {
                let kind = if p.is_wireless { "wireless" } else { "wired" };
                println!("{:<20} {:<10} {:>8}", p.name, kind, p.priority);
            }
            match mgr.get_best_path() {
                Some(best) => {
                    println!("best path     : {} (priority {})", best.name, best.priority)
                }
                None => println!("best path     : none"),
            }
            println!("telemetry     : {:.2}", mgr.get_telemetry());
        }
        Cmd::Brain { iterations } => {
            let tracker = bjorn_core::intel::StatisticsTracker::new();
            let conn = bjorn_core::connectivity::SmartConnectivityManager::new();
            let mut orch = bjorn_core::engine_brain::BjornOrchestrator::new(tracker, conn);
            let display = bjorn_core::engine_brain::MockDisplay;
            bjorn_core::engine_brain::main_loop(&mut orch, &display, Some(iterations));
        }
        Cmd::Status => {
            let (_headers, rows) = bjorn_core::netkb::read_netkb(&shared.netkbfile())?;
            let alive = rows.iter().filter(|r| r.alive).count();
            let ports: usize = rows.iter().map(|r| r.ports.len()).sum();
            println!("netkb file    : {}", shared.netkbfile().display());
            println!("rows          : {}", rows.len());
            println!("alive hosts   : {}", alive);
            println!("open ports    : {}", ports);
        }
        Cmd::Comment { theme } => {
            let bank = bjorn_core::comments::CommentBank::load(Some(&shared.comments_file()));
            println!("{}", bank.pick(&theme));
        }
    }
    Ok(())
}
