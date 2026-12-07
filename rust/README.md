# Bjorn — Rust rewrite (workspace)

Rust port of the Bjorn_reborn Python network-recon engine, built to run
fast on CPU-only hardware (validated on the Omarchy ThinkPad L14).
Engine core + network scanner are ported and verified; the action
plugins and web UI are reserved stubs for future batches.

## Layout

| crate | replaces | status |
|---|---|---|
| `bjorn-core` | `utils/shared.py`, `utils/comment.py`, `utils/logger.py`, `bjorn_reborn/{intel,connectivity,engine}.py`, netkb.csv state model, actions registry | ported — 41 tests |
| `bjorn-scanner` | `actions/scanning.py`, `actions/nmap_vuln_scanner.py` | ported — 13 tests (+1 ignored live test) |
| `bjorn-engine` | main entry point → typed CLI | ported |
| `bjorn-actions` | `actions/*` (SSH/SMB/FTP/RDP/Telnet/SQL steal + connectors, IDLE) | reserved stub |
| `bjorn-web` | `web/` livestatus UI | reserved stub |

## CLI

```bash
cargo build --release -p bjorn-engine
./target/release/bjorn-engine [--dir data] [--debug] \
    discover | vuln <ip> | connectivity | brain [--iterations N] | status | comment [--theme T]
```

- `discover` — full async network sweep → netkb.csv + livestatus.csv update
- `vuln <ip>` — nmap vulnerability scan (degrades cleanly without nmap)
- `connectivity` — interface/best-path/telemetry report
- `brain` — OS-driven orchestration loop (topology + intel state machine)
- `status` / `comment` — netkb summary / comment-bank picker

## Verify

```bash
mise run verify   # cargo fmt --check + clippy -D warnings + cargo test --workspace
```

## Faster than Python (documented)

- **One async sweep replaces two scans**: 512-concurrent tokio TCP probes
  with per-probe timeout + ping fallback, instead of `nmap -sn` followed by
  a semaphore(8)-threaded port scan — and basic discovery needs no nmap
  binary at all.
- **Compile-time action registry**: `actions.json` is generated from a
  `const` table; Python re-imported every action module per run.
- **Typed CSV state model**: netkb rows are structs, not dict-of-dicts
  shuffled through string keys.
- **Release profile**: thin LTO, 1 codegen unit, stripped binaries.

## Better than Python (documented deviations)

- **netkb dead-marking fixed**: Python's `update_netkb` marked *every* row
  dead after each scan; the Rust version implements the evident intent —
  rows discovered this sweep are alive, previously-known rows that were
  NOT discovered are marked dead.
- **Comment bank never crashes**: the 59 KB bank is embedded as an asset;
  a missing/malformed state file falls back to it (Python crashed without
  the file).
- **Discovery parsers are total**: malformed `ip` output lines are skipped,
  never panic; interface name is taken from the token before `inet`
  (correct for `ip -o -4 addr show` layout).
- **Logging**: `RUST_LOG`-driven EnvFilter + daily-rotating file log
  (Python: 5 MB × 2 rotation); the custom SUCCESS level renders as
  `INFO` + `SUCCESS:` prefix because tracing has no custom levels.
- **Connectivity telemetry**: nmcli WiFi strength when available
  (5 s timeout), else the stable base + jitter — parity with the Python
  mock's observable range.

## Parity notes

Behavioral parity with the Python original is preserved per module and
tested (54 unit tests); every deliberate deviation is listed above and
commented at the code site.
