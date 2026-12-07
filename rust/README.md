# Bjorn Rust Port (engine core)

Side-by-side with the Python original: `../Bjorn.py` + `../bjorn_reborn/` remain
the reference implementation; this directory is the Rust port.

## Status

| Python source | Rust module | Status |
|---|---|---|
| `bjorn_reborn/intel.py` | `src/intel.rs` | ✅ ported + parity tests |
| `bjorn_reborn/connectivity.py` | `src/connectivity.rs` | ✅ ported + parity tests |
| `bjorn_reborn/engine.py` | `src/engine.rs` | ✅ ported (sync mirror) |
| `engine.py __main__` | `src/main.rs` | ✅ wired |
| `Bjorn.py` (threads/display/webapp) | — | future phase |
| `actions/*`, `utils/*`, display, webapp | — | future phase |

## Run & verify (Omarchy-native)

```bash
cd rust
mise run verify               # fmt + lint(clippy) + test — one command
cargo run                     # orchestration loop (Ctrl-C to stop)
cargo run -- --once           # single-iteration smoke test
cargo run -- --mock --once    # mock telemetry (~100 ± 5)
cargo run -- --iterations N   # bounded loop
```

## Parity notes / documented deviations

- **asyncio → sync**: stdlib `thread::sleep(2)` mirror; log/message formats match
  the Python original so outputs can be diffed (`MODE TRANSITION: X -> Y`,
  `!!! ANOMALY DETECTED !!! [Value: v]`, `[MOCK DISPLAY] Mode: M | Signal: v`,
  `NETWORK TOPOLOGY CHANGE DETECTED: old -> new`).
- **Zero crates**: `Cargo.toml` has no dependencies. Jitter uses a seeded
  xorshift64 in place of Python's `random.uniform`.
- **nmcli 5s timeout** mirrored via worker thread + `recv_timeout`
  (Python: `asyncio.wait_for(..., timeout=5.0)`).
- **`--once` / `--iterations N` / `--mock` flags**: dev/CI hatches; Python's
  `__main__` runs the loop forever until KeyboardInterrupt.
- **Topology monitor owns its connectivity view** (Python shares the instance;
  `get_best_path` rescans per call, so observable behavior is identical).
- **Anomaly branch does not record the observation** — exact Python parity.
- Statistics are **population** sigma (divides by len), guards `< 5` and
  `sigma == 0` mirrored exactly (intel.py).