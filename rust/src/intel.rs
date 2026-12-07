//! Rust port of `bjorn_reborn/intel.py` — adaptive statistical thresholds.
//!
//! Sliding window of observations; anomaly when `|value - mu| > k * sigma`.
//! Guards and formulas mirror the Python original exactly (population sigma —
//! divides by len, not len-1; fewer than 5 observations and zero sigma both
//! mean "no anomaly verdict"). Standard library only.

use std::collections::VecDeque;

/// Sliding-window statistics tracker (port of `intel.py::StatisticsTracker`).
#[derive(Debug, Clone)]
pub struct StatisticsTracker {
    history: VecDeque<f64>,
    window_size: usize,
}

impl StatisticsTracker {
    /// Mirrors `StatisticsTracker(window_size: int = 20)`.
    pub fn new() -> Self {
        Self::with_window_size(20)
    }

    pub fn with_window_size(window_size: usize) -> Self {
        Self {
            history: VecDeque::with_capacity(window_size),
            window_size,
        }
    }

    /// Appends an observation, evicting the oldest when the window is full
    /// (mirrors `collections.deque(maxlen=window_size)`).
    pub fn add_observation(&mut self, value: f64) {
        if self.history.len() == self.window_size {
            self.history.pop_front();
        }
        self.history.push_back(value);
    }

    /// Population mean; `0.0` when history is empty (mirrors Python).
    pub fn mean(&self) -> f64 {
        if self.history.is_empty() {
            return 0.0;
        }
        self.history.iter().sum::<f64>() / self.history.len() as f64
    }

    /// Population standard deviation; `0.0` when fewer than 2 observations.
    /// Note: divides by `len` (population), exactly like the Python original.
    pub fn std_dev(&self) -> f64 {
        if self.history.len() < 2 {
            return 0.0;
        }
        let mean = self.mean();
        let variance = self
            .history
            .iter()
            .map(|x| (x - mean) * (x - mean))
            .sum::<f64>()
            / self.history.len() as f64;
        variance.sqrt()
    }

    /// Two-sided anomaly check with the Python guards mirrored exactly:
    /// `< 5` observations -> false; `sigma == 0` -> false; otherwise
    /// `abs(value - mu) > k * sigma`.
    #[allow(clippy::float_cmp)] // `sigma == 0.0` mirrors Python's `if sigma == 0`
    pub fn is_anomaly(&self, value: f64, k: f64) -> bool {
        if self.history.len() < 5 {
            return false;
        }
        let mu = self.mean();
        let sigma = self.std_dev();
        if sigma == 0.0 {
            return false;
        }
        (value - mu).abs() > k * sigma
    }

    /// Parity accessors (mirror the Python deque's observable surface;
    /// exercised by the parity tests below).
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.history.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.history.is_empty()
    }
}

impl Default for StatisticsTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// Fills a tracker with a realistic varied history (mirrors test fixtures
    /// used against the Python implementation).
    fn filled() -> StatisticsTracker {
        let mut t = StatisticsTracker::new();
        for v in [10.0, 12.0, 11.0, 13.0, 12.0] {
            t.add_observation(v);
        }
        t
    }

    #[test]
    fn empty_tracker_semantics() {
        let t = StatisticsTracker::new();
        assert!(approx(t.mean(), 0.0));
        assert!(approx(t.std_dev(), 0.0));
        assert!(!t.is_anomaly(1000.0, 3.0)); // < 5 observations guard
    }

    #[test]
    fn window_evicts_oldest_beyond_capacity() {
        let mut t = StatisticsTracker::with_window_size(5);
        for v in 1..=8 {
            t.add_observation(v as f64);
        }
        assert_eq!(t.len(), 5);
        assert!(approx(t.mean(), 6.0)); // (4+5+6+7+8)/5 == 6.0
    }

    #[test]
    fn population_std_dev_matches_known_value() {
        // Classic population dataset: mean 5, sigma 2 (population, not sample).
        let mut t = StatisticsTracker::new();
        for v in [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0] {
            t.add_observation(v);
        }
        assert!(approx(t.mean(), 5.0));
        assert!(approx(t.std_dev(), 2.0));
    }

    #[test]
    fn single_observation_has_zero_std_dev() {
        let mut t = StatisticsTracker::new();
        t.add_observation(42.0);
        assert!(approx(t.std_dev(), 0.0));
        assert!(!t.is_anomaly(999.0, 3.0)); // < 5 guard dominates anyway
    }

    #[test]
    fn constant_history_has_zero_sigma_and_never_anomalizes() {
        let mut t = StatisticsTracker::new();
        for _ in 0..6 {
            t.add_observation(7.0);
        }
        assert!(approx(t.std_dev(), 0.0));
        assert!(!t.is_anomaly(7.0, 3.0)); // sigma == 0 guard
        assert!(!t.is_anomaly(100.0, 3.0)); // still false: zero-sigma guard
    }

    #[test]
    fn detects_upper_and_lower_anomalies() {
        let t = filled();
        // mu = 11.6, sigma ~= 0.894; k=3 -> band ~= (8.9, 14.3)
        assert!(t.is_anomaly(100.0, 3.0)); // upper anomaly
        assert!(!t.is_anomaly(12.0, 3.0)); // inside band
        assert!(t.is_anomaly(1.0, 3.0)); // lower anomaly
    }

    #[test]
    fn k_scales_the_band() {
        let t = filled();
        // value 15: |15 - 11.6| = 3.4; with k=1 band is exceeded, k=10 is not
        assert!(t.is_anomaly(15.0, 1.0));
        assert!(!t.is_anomaly(15.0, 10.0));
    }

    #[test]
    fn default_matches_new() {
        let d = StatisticsTracker::default();
        assert!(approx(d.mean(), 0.0));
        assert!(d.is_empty());
    }
}
