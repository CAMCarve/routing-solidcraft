//! Joining the passes of a toolpath into the one line the machine draws: the moves it makes
//! between them.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`joined_by_travel`).
//!
//! | Rust                 | Upstream           |
//! |----------------------|--------------------|
//! | [`joined_by_travel`] | `joined_by_travel` |
//!
//! Deviations: upstream's `[f64; 3]` points are [`Vec3`]s. The formulas, the 1e-9 "same spot"
//! test over all three coordinates and the lift height are upstream's.

use cad_values::Vec3;

/// Passes' points (each as drawn) joined into one line by the moves the machine makes between
/// them: straight up to `safe_z`, across at that height, and down to the next pass's start. A
/// pass starting where the last ended needs no move. Empty passes are skipped.
pub fn joined_by_travel(passes: &[Vec<Vec3>], safe_z: f64) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for pass in passes.iter().filter(|p| !p.is_empty()) {
        if let (Some(&last), Some(&first)) = (out.last(), pass.first()) {
            let same = (last.x - first.x).abs() < 1e-9
                && (last.y - first.y).abs() < 1e-9
                && (last.z - first.z).abs() < 1e-9;
            if !same {
                let up = safe_z.max(last.z).max(first.z);
                out.push(Vec3::new(last.x, last.y, up));
                out.push(Vec3::new(first.x, first.y, up));
            }
        }
        out.extend_from_slice(pass);
    }
    out
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;

    use super::joined_by_travel;

    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn passes_are_joined_by_the_moves_between_them() {
        // Ported from Carvepath's `passes_are_joined_by_the_moves_between_them`
        // (crates/engine/tests/ops.rs): the same passes at the same safe height give the same
        // line — up over the last point, across at the safe height, down to the next pass's
        // start; a pass starting where the last ended needs no move; an empty pass is skipped.
        let a = vec![v3(0.0, 0.0, -1.0), v3(10.0, 0.0, -1.0)];
        let b = vec![v3(10.0, 0.0, -2.0), v3(0.0, 0.0, -2.0)];
        let c = vec![v3(0.0, 0.0, -2.0), v3(0.0, 5.0, -2.0)];
        let far = vec![v3(50.0, 50.0, -1.0), v3(60.0, 50.0, -1.0)];
        let line = joined_by_travel(&[a, b, c, Vec::new(), far], 5.0);
        assert_eq!(
            line,
            vec![
                v3(0.0, 0.0, -1.0),
                v3(10.0, 0.0, -1.0),
                // Up to the safe height and down again, over the same spot.
                v3(10.0, 0.0, 5.0),
                v3(10.0, 0.0, 5.0),
                v3(10.0, 0.0, -2.0),
                v3(0.0, 0.0, -2.0),
                // Starts where the last ended: no move.
                v3(0.0, 0.0, -2.0),
                v3(0.0, 5.0, -2.0),
                // Up, across at the safe height, down.
                v3(0.0, 5.0, 5.0),
                v3(50.0, 50.0, 5.0),
                v3(50.0, 50.0, -1.0),
                v3(60.0, 50.0, -1.0),
            ]
        );
    }

    #[test]
    fn a_lone_pass_or_an_empty_list_needs_no_moves() {
        // One pass comes back as it is; no passes, no line. The lift height only matters between
        // passes: a pass deeper than the safe height is still lifted to it.
        let a = vec![v3(0.0, 0.0, -3.0), v3(1.0, 0.0, -3.0)];
        assert_eq!(joined_by_travel(std::slice::from_ref(&a), 5.0), a);
        assert!(joined_by_travel(&[], 5.0).is_empty());
        assert!(joined_by_travel(&[Vec::new()], 5.0).is_empty());
        // A pass ending deeper than the safe height lifts to the safe height, not to its own end.
        let b = vec![v3(5.0, 0.0, -3.0)];
        assert_eq!(
            joined_by_travel(&[a, b], 5.0),
            vec![
                v3(0.0, 0.0, -3.0),
                v3(1.0, 0.0, -3.0),
                v3(1.0, 0.0, 5.0),
                v3(5.0, 0.0, 5.0),
                v3(5.0, 0.0, -3.0),
            ]
        );
    }
}
