//! Logging setup — parity with `utils/logger.py` (rich console + rotating
//! file), implemented with `tracing`:
//! - one EnvFilter (from `RUST_LOG`, else debug/info per `debug_mode`)
//!   applied registry-wide to both layers
//! - console layer: pretty, ANSI
//! - file layer: daily-rotating `data/logs/bjorn.log` (Python rotated at
//!   5 MB x 2; daily rotation is the tracing-appender equivalent)
//!
//! Deviation (documented): Python's custom SUCCESS level (25) is rendered
//! here as `INFO` records prefixed with `SUCCESS:` via the `success!`
//! macro — tracing has no custom levels, log *content* parity is kept.

use std::path::Path;
use std::sync::Once;

use anyhow::Result;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

static INIT: Once = Once::new();

/// Initializes the global tracing subscriber exactly once.
/// `debug=true` raises the default level to debug (parity with the
/// `log_debug` config flag driving logger levels). Degrades to
/// console-only when the log directory is unwritable — never fails.
pub fn init_logging(log_dir: &Path, debug: bool) -> Result<()> {
    INIT.call_once(|| {
        let base = if debug { "debug" } else { "info" };
        // keep third-party noise down (russh logs per-connection at debug)
        let filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new(format!("{base},russh=warn,rusock=warn")));

        let file_layer = std::fs::create_dir_all(log_dir).ok().map(|()| {
            let writer = tracing_appender::rolling::daily(log_dir, "bjorn.log");
            fmt::layer().with_writer(writer).with_ansi(false)
        });

        let registry = tracing_subscriber::registry().with(filter);
        let console = fmt::layer();
        match file_layer {
            Some(fl) => registry.with(console).with(fl).init(),
            None => registry.with(console).init(),
        };
    });
    Ok(())
}

/// Emits a record that the Python logger would have written at its custom
/// SUCCESS level (25). Call sites read like the original
/// `logger.success(...)`.
#[macro_export]
macro_rules! success {
    ($($arg:tt)+) => {
        tracing::info!(target: "bjorn", "SUCCESS: {}", format!($($arg)+))
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn init_is_idempotent() {
        let dir = std::env::temp_dir().join("bjorn-core-logger-test");
        super::init_logging(&dir, true).unwrap();
        super::init_logging(&dir, false).unwrap(); // second call: no panic
        tracing::info!("logger smoke");
    }
}
