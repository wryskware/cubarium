//! Pure measurement accumulation; explicit inputs, no clock dependency.
pub(crate) fn sample(sum: f64, peak: f64, ms: f64) -> (f64, f64) {
    (sum + ms, peak.max(ms))
}

#[cfg(test)]
mod tests {
    #[test]
    fn render_meter_accumulates_sum_and_peak() {
        let mut totals = (0.0, 0.0);
        for ms in [2.0, 5.0, 1.0] {
            totals = super::sample(totals.0, totals.1, ms);
        }
        assert_eq!(totals, (8.0, 5.0));
        assert_eq!(super::sample(8.0, 5.0, 0.0), (8.0, 5.0));
    }
}
