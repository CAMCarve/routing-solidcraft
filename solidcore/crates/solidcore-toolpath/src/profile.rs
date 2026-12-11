//! Which way round a profile the tool travels: climb or conventional, and the loop orientation
//! each cutting direction wants.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Direction`, `orient`).
//!
//! | Rust        | Upstream     |
//! |-------------|--------------|
//! | [`Direction`] | `Direction` |
//! | [`orient`]    | `orient`     |
//!
//! Deviations: upstream's `[f64; 2]` points are [`Vec2`]s, and [`Direction`] carries no serde
//! derive until the parameter types do (P2.1): this crate depends on no serializer. The rest —
//! the signed-area test, the material-side rule and the reversal — is upstream's. The offset half
//! of the profile (`Side`, `side_loops`, `profile`) is ported with the offset decision (routing
//! issue #4).

use cad_values::Vec2;

use super::region::signed_area;

/// Which way round the cut the tool travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Climb milling: with a clockwise spindle the material stays on the tool's right.
    Climb,
    /// Conventional milling: the material on the tool's left.
    Conventional,
}

/// Orient a loop for the cutting direction. With a clockwise spindle, climb milling keeps the
/// material on the tool's right. `material_inside` says whether the material is inside this loop
/// (to its left when the loop runs counter-clockwise).
pub fn orient(mut ring: Vec<Vec2>, material_inside: bool, dir: Direction) -> Vec<Vec2> {
    let ccw = signed_area(&ring) > 0.0;
    // Material on the right when the material is inside a clockwise loop, or outside a
    // counter-clockwise one.
    let material_right = material_inside != ccw;
    let want_right = dir == Direction::Climb;
    if material_right != want_right {
        ring.reverse();
    }
    ring
}

#[cfg(test)]
mod tests {
    use super::{orient, Direction};
    use cad_values::Vec2;

    /// A 4x4 square running anticlockwise: signed area +16.
    fn ccw_square() -> Vec<Vec2> {
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 4.0),
        ]
    }

    #[test]
    fn orient_keeps_the_material_on_the_tool_right_for_climb() {
        // Hand-checked against the rule: material inside a clockwise loop, or outside a
        // counter-clockwise one, is on the right; climb wants it there, conventional the other
        // side. The four combinations of (material inside, loop anticlockwise) decide whether
        // the anticlockwise square is reversed.
        // Material inside, loop anticlockwise: material on the left, so climb reverses it to
        // clockwise and conventional keeps it.
        let climb = orient(ccw_square(), true, Direction::Climb);
        assert_eq!(
            climb,
            vec![
                Vec2::new(0.0, 4.0),
                Vec2::new(4.0, 4.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(0.0, 0.0),
            ],
            "climb reverses the anticlockwise loop when the material is inside"
        );
        assert_eq!(
            orient(ccw_square(), true, Direction::Conventional),
            ccw_square()
        );
        // Material outside, loop anticlockwise: material already on the right, so climb keeps
        // it and conventional reverses it.
        assert_eq!(orient(ccw_square(), false, Direction::Climb), ccw_square());
        let conv = orient(ccw_square(), false, Direction::Conventional);
        assert_eq!(
            conv,
            vec![
                Vec2::new(0.0, 4.0),
                Vec2::new(4.0, 4.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(0.0, 0.0),
            ]
        );
    }

    #[test]
    fn orient_takes_the_clockwise_loop_the_other_way_round() {
        // The same square clockwise: the material side of each direction flips with the loop's
        // own winding, so the reversals above flip with it.
        let cw = vec![
            Vec2::new(0.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        assert_eq!(
            orient(cw.clone(), true, Direction::Climb),
            cw,
            "material inside a clockwise loop is already on the right"
        );
        assert_eq!(
            orient(cw.clone(), true, Direction::Conventional),
            ccw_square(),
            "conventional reverses it"
        );
        assert_eq!(orient(cw.clone(), false, Direction::Conventional), cw);
        assert_eq!(orient(cw, false, Direction::Climb), ccw_square());
    }

    #[test]
    fn orient_treats_a_degenerate_loop_as_clockwise() {
        // A two-point "loop" has no area: not counter-clockwise, so it orients as a clockwise
        // one (upstream's `signed_area > 0` test does the same): material inside is already on
        // the right for climb, and conventional reverses it.
        let sliver = vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0)];
        assert_eq!(orient(sliver.clone(), true, Direction::Climb), sliver);
        assert_eq!(
            orient(sliver, true, Direction::Conventional),
            vec![Vec2::new(4.0, 0.0), Vec2::new(0.0, 0.0)]
        );
    }
}
