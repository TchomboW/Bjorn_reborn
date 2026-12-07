//! Themed random comments — parity with `utils/comment.py` (Commentaireia):
//! comment banks keyed by status theme (`IDLE`, action statuses, ...),
//! picked at most once per `comment_delaymin..comment_delaymax` second
//! window.
//!
//! Deviations (documented, all improvements):
//! - banks load from the embedded asset (the repo's comments.json, 59 KB)
//!   with the state-dir file overriding when present — Python required the
//!   file to exist and crashed otherwise
//! - the on-disk cache file is replaced by in-memory "last pick" state
//!   (the cache existed to survive restarts; comments are stateless anyway)

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// Embedded default bank (the repo's `resources/comments/comments.json`).
const EMBEDDED: &str = include_str!("assets/comments.json");

pub struct CommentBank {
    themes: BTreeMap<String, Vec<String>>,
}

impl CommentBank {
    /// Loads `path` when present AND valid, else the embedded default.
    pub fn load(path: Option<&Path>) -> Self {
        let raw = match path {
            Some(p) if p.exists() => std::fs::read_to_string(p).ok(),
            _ => None,
        };
        // valid file wins; missing OR malformed file → embedded default
        let parsed: BTreeMap<String, Vec<String>> = raw
            .as_deref()
            .and_then(|text| serde_json::from_str::<BTreeMap<String, Vec<String>>>(text).ok())
            .unwrap_or_else(|| serde_json::from_str(EMBEDDED).unwrap_or_default());
        Self { themes: parsed }
    }

    /// Random comment for `theme`; falls back to the IDLE bank, then to a
    /// static string when the bank is empty (Python logged and returned
    /// nothing — a always-working comment stream is the better behavior).
    pub fn pick(&self, theme: &str) -> String {
        let rng = rand_u64();
        if let Some(list) = self.themes.get(theme) {
            if let Some(c) = list.get((rng % list.len() as u64) as usize) {
                return c.clone();
            }
        }
        if let Some(list) = self.themes.get("IDLE") {
            if let Some(c) = list.get((rng % list.len() as u64) as usize) {
                return c.clone();
            }
        }
        "Hacking away...".to_string()
    }

    pub fn theme_count(&self) -> usize {
        self.themes.len()
    }
}

/// Delay gate — parity with comment.py's min/max delay + cache semantics.
pub struct CommentGate {
    last: Option<Instant>,
    min: Duration,
    max: Duration,
    next_gap: Duration,
}

impl CommentGate {
    pub fn new(min_secs: u64, max_secs: u64) -> Self {
        let (min, max) = if min_secs >= max_secs {
            (min_secs.max(1), min_secs.max(1) + 1)
        } else {
            (min_secs, max_secs)
        };
        Self {
            last: None,
            min: Duration::from_secs(min),
            max: Duration::from_secs(max),
            next_gap: Duration::from_secs(min),
        }
    }

    /// True when the gate is open (enough time elapsed); on open, rolls a
    /// new random gap in [min, max] (parity with the Python delay logic).
    pub fn open(&mut self) -> bool {
        match self.last {
            None => true,
            Some(t) => {
                if t + self.next_gap <= Instant::now() {
                    self.roll_gap();
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Marks a comment as displayed (starts the delay window).
    pub fn mark(&mut self) {
        self.last = Some(Instant::now());
        self.roll_gap();
    }

    fn roll_gap(&mut self) {
        let span = self.max.saturating_sub(self.min).as_nanos().max(1) as u64;
        let extra = rand_u64() % span;
        self.next_gap = self.min + Duration::from_nanos(extra);
    }
}

/// xorshift64 from the clock (stdlib has no rand; same approach as
/// connectivity.rs — runs differ like Python's `random` does).
fn rand_u64() -> u64 {
    let mut x = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x2545_F491_4F6C_DD1D);
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    x | 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_bank_loads_with_idle_theme() {
        let bank = CommentBank::load(None);
        assert!(bank.theme_count() > 0);
        let c = bank.pick("IDLE");
        assert!(!c.is_empty());
        // unknown theme falls back to IDLE bank (non-empty in the asset)
        let c2 = bank.pick("no_such_theme_xyz");
        assert!(!c2.is_empty());
    }

    #[test]
    fn state_file_overrides_embedded() {
        let dir = std::env::temp_dir().join(format!("bjorn-comments-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("comments.json");
        std::fs::write(&p, r#"{"IDLE": ["only-one"]}"#).unwrap();
        let bank = CommentBank::load(Some(&p));
        assert_eq!(bank.pick("IDLE"), "only-one");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn invalid_file_falls_back_to_embedded() {
        let dir = std::env::temp_dir().join(format!("bjorn-comments-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("comments.json");
        std::fs::write(&p, "{not json").unwrap();
        let bank = CommentBank::load(Some(&p));
        assert!(bank.theme_count() > 0); // embedded saved us
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn gate_opens_immediately_then_closes() {
        let mut g = CommentGate::new(15, 30);
        assert!(g.open()); // first call always open
        g.mark();
        assert!(!g.open()); // just marked → closed
    }
}
