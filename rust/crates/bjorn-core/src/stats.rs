//! Stats formulas — exact parity with `SharedData::update_stats`:
//! ```text
//! coinnbr = networkkbnbr*5 + crednbr*5 + datanbr*5 + zombiesnbr*10 + attacksnbr*5 + vulnnbr*2
//! levelnbr = int(networkkbnbr*0.1 + crednbr*0.2 + datanbr*0.1 + zombiesnbr*0.5 + attacksnbr + vulnnbr*0.01)
//! ```

use crate::config::Counters;

/// Recomputes `coinnbr`/`levelnbr` from the other counters (mutates in
/// place, like the Python method).
pub fn update_stats(c: &mut Counters) {
    c.coinnbr = c.networkkbnbr * 5
        + c.crednbr * 5
        + c.datanbr * 5
        + c.zombiesnbr * 10
        + c.attacksnbr * 5
        + c.vulnnbr * 2;
    let level = c.networkkbnbr as f64 * 0.1
        + c.crednbr as f64 * 0.2
        + c.datanbr as f64 * 0.1
        + c.zombiesnbr as f64 * 0.5
        + c.attacksnbr as f64
        + c.vulnnbr as f64 * 0.01;
    c.levelnbr = level as u64; // int() truncation, parity with Python
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_match_python() {
        let mut c = Counters {
            networkkbnbr: 10,
            crednbr: 5,
            datanbr: 2,
            zombiesnbr: 1,
            attacksnbr: 3,
            vulnnbr: 7,
            ..Default::default()
        };
        update_stats(&mut c);
        // coin: 10*5 + 5*5 + 2*5 + 1*10 + 3*5 + 7*2 = 50+25+10+10+15+14 = 124
        assert_eq!(c.coinnbr, 124);
        // level: 1.0 + 1.0 + 0.2 + 0.5 + 3 + 0.07 = 5.77 -> int 5
        assert_eq!(c.levelnbr, 5);
    }

    #[test]
    fn empty_counters_stay_zero() {
        let mut c = Counters::default();
        update_stats(&mut c);
        assert_eq!(c.coinnbr, 0);
        assert_eq!(c.levelnbr, 0);
    }
}
