//! What a holding of a fund is worth in your currency, and what today's
//! estimate means in money.

/// A holding in your (the base) currency.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// Worth at the official price the estimate is measured from.
    pub value_then: f64,
    /// Today's gain or loss; `None` without an estimate.
    pub gain: Option<f64>,
}

/// `units` of a fund at `price` (in the fund's currency), with `rate_now`
/// units of your currency per unit of the fund's. `returns` is the
/// estimate's (return in the fund's currency, return in yours), if any.
pub fn position(units: f64, price: f64, rate_now: f64, returns: Option<(f64, f64)>) -> Position {
    match returns {
        Some((nav_return, base_return)) => {
            // The estimate's currency move, taken back out of today's rate.
            let rate_then = rate_now * (1.0 + nav_return) / (1.0 + base_return);
            let value_then = units * price * rate_then;
            Position {
                value_then,
                gain: Some(value_then * base_return),
            }
        }
        None => Position {
            value_then: units * price * rate_now,
            gain: None,
        },
    }
}

/// Several holdings together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Total {
    /// Sum of the gains of the holdings that have one.
    pub gain: Option<f64>,
    /// `gain` as a share of what those holdings were worth then.
    pub change: Option<f64>,
    /// What all the holdings were worth then.
    pub value_then: f64,
    /// Holdings with a gain.
    pub covered: usize,
    /// All holdings.
    pub owned: usize,
}

/// The total of `positions`; `None` when there are none.
pub fn total(positions: &[Position]) -> Option<Total> {
    if positions.is_empty() {
        return None;
    }
    let covered: Vec<(f64, f64)> = positions
        .iter()
        .filter_map(|p| p.gain.map(|g| (p.value_then, g)))
        .collect();
    let gain = (!covered.is_empty()).then(|| covered.iter().map(|(_, g)| g).sum::<f64>());
    let then: f64 = covered.iter().map(|(v, _)| v).sum();
    Some(Total {
        gain,
        change: gain.filter(|_| then > 0.0).map(|g| g / then),
        value_then: positions.iter().map(|p| p.value_then).sum(),
        covered: covered.len(),
        owned: positions.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_in_the_fund_currency() {
        let p = position(10.0, 100.0, 1.0, Some((0.02, 0.02)));
        assert!((p.value_then - 1000.0).abs() < 1e-9);
        assert!((p.gain.unwrap() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn position_takes_the_currency_move_out_of_the_rate() {
        // USD fund: price 50, now 10.5 SEK/USD; fund +1 % in USD, +6.05 % in SEK (USD +5 %).
        let p = position(2.0, 50.0, 10.5, Some((0.01, 0.0605)));
        assert!((p.value_then - 1000.0).abs() < 1e-6);
        assert!((p.gain.unwrap() - 60.5).abs() < 1e-6);
    }

    #[test]
    fn position_without_an_estimate_has_no_gain() {
        let p = position(10.0, 100.0, 1.0, None);
        assert_eq!(p.gain, None);
        assert!((p.value_then - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn total_counts_covered_funds_only() {
        let t = total(&[
            position(10.0, 100.0, 1.0, Some((0.02, 0.02))),
            position(1.0, 500.0, 1.0, None),
        ])
        .unwrap();
        assert_eq!((t.covered, t.owned), (1, 2));
        assert!((t.gain.unwrap() - 20.0).abs() < 1e-9);
        assert!((t.change.unwrap() - 0.02).abs() < 1e-9);
        assert!((t.value_then - 1500.0).abs() < 1e-9);
        assert!(total(&[]).is_none());
    }
}
