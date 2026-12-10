pub(crate) fn repeats(mut values: Vec<f64>) -> (Option<f64>, Option<f64>) {
    if values.is_empty() {
        return (None, None);
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let median = f64::midpoint(values[n / 2], values[(n - 1) / 2]);
    let p90 = values[n - n / 10 - 1]; // Nearest rank.
    (Some(median), Some(p90))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_samples_use_median_and_nearest_rank_p90() {
        assert_eq!(repeats(vec![]), (None, None));
        assert_eq!(repeats(vec![1.0]), (Some(1.0), Some(1.0)));
        assert_eq!(
            repeats((1..=10).rev().map(f64::from).collect()),
            (Some(5.5), Some(9.0))
        );
    }
}
