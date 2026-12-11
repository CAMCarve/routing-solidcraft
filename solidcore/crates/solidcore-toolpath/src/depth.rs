//! Splitting a cut depth into equal passes.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`pass_depths`).
//!
//! | Rust          | Upstream      |
//! |---------------|---------------|
//! | [`pass_depths`] | `pass_depths` |
//!
//! Deviations: a non-finite depth, or a pass step that is not positive and finite, gives no
//! passes: upstream divided the depth by the step and hung or overflowed on a zero or
//! non-finite one. The formula is upstream's otherwise.

/// Equal pass depths (each at most `pass_depth`) from the top down to `depth`, evenly spread:
/// the deepest even split into whole passes.
pub fn pass_depths(depth: f64, pass_depth: f64) -> Vec<f64> {
    if !depth.is_finite() || !pass_depth.is_finite() || pass_depth <= 0.0 {
        return Vec::new();
    }
    let n = (depth / pass_depth - 1e-9).ceil().max(1.0) as usize;
    (1..=n).map(|k| depth * k as f64 / n as f64).collect()
}

#[cfg(test)]
mod tests {
    use super::pass_depths;

    #[test]
    fn pass_depths_split_the_depth_evenly() {
        // Hand-checked: 1 mm in steps of at most 0.5 is two passes at 0.5 and 1.0; 0.6 mm in
        // steps of at most 0.5 is two at 0.3 and 0.6; 1 mm in steps of at most 0.3 is four
        // quarters, the ceil of 3.33.
        assert_eq!(pass_depths(1.0, 0.5), vec![0.5, 1.0]);
        assert_eq!(pass_depths(0.6, 0.5), vec![0.3, 0.6]);
        assert_eq!(pass_depths(1.0, 0.3), vec![0.25, 0.5, 0.75, 1.0]);
        // A depth already inside one step is one pass at the depth.
        assert_eq!(pass_depths(0.4, 0.5), vec![0.4]);
    }

    #[test]
    fn hostile_steps_and_depths_give_no_passes() {
        // New (Carvepath hung or overflowed on these): a zero or negative step, and any
        // non-finite depth or step.
        assert!(pass_depths(1.0, 0.0).is_empty());
        assert!(pass_depths(1.0, -0.5).is_empty());
        assert!(pass_depths(f64::NAN, 0.5).is_empty());
        assert!(pass_depths(f64::INFINITY, 0.5).is_empty());
        assert!(pass_depths(1.0, f64::INFINITY).is_empty());
    }
}
