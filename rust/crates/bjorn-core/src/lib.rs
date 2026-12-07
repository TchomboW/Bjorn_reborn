//! bjorn-core — the shared foundation of the Bjorn Rust rewrite.
//!
//! Ports, with Python-parity semantics preserved and documented per module:
//! - `config` ← `utils/shared.py::SharedData` (paths, config load/save, runtime state)
//! - `netkb` ← netkb.csv state model (MAC-keyed rows, status timestamps)
//! - `registry` ← `actions/*.py` `b_*` module attributes → `actions.json` (compile-time registry)
//! - `comments` ← `utils/comment.py` (themed random comments + delay gate)
//! - `stats` ← `SharedData::update_stats` (coin/level formulas)
//! - `logger` ← `utils/logger.py` (console + rotating file)
//! - `intel` ← `bjorn_reborn/intel.py::StatisticsTracker` (3-sigma)
//! - `connectivity` ← `bjorn_reborn/connectivity.py::SmartConnectivityManager`
//! - `engine_brain` ← `bjorn_reborn/engine.py` (STABLE/ALERT state machine)

pub mod comments;
pub mod config;
pub mod connectivity;
pub mod engine_brain;
pub mod intel;
pub mod logger;
pub mod netkb;
pub mod registry;
pub mod stats;

pub use config::{BjornConfig, RuntimeState, SharedData};
