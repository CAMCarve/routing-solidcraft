//! Straight-sided inlay: a pocket and a plug cut with a flat end mill, the plug mirrored about the
//! shapes' vertical centre line so it seats face down where the pocket is.
//!
//! An end mill pocketing a shape rounds its convex corners to the tool's radius and leaves its
//! concave ones sharp. Cutting a plug from outside, it rounds the concave corners and leaves the
//! convex ones sharp. Cut straight from the drawing, the two would not fit. Both are therefore cut
//! from one shape whose every corner, convex and concave, is rounded to at least the radius: the
//! pocket is that shape, and the plug is that shape shrunk by the clearance. Rounded so, each is
//! exactly what the tool cuts, and the plug sits in the pocket with the clearance all round.
//!
//! Each drawn shape is rounded on its own, so two pockets close together keep the wood between
//! them.

use cad_geom::ring::Ring;
use cad_geom::Aabb2;
use cad_values::Vec2;

use super::offset::rounded_and_shrunk;
use super::region::{narrowest_gap, signed_area, Region};

/// How many times a shape is rounded both ways at most before it is taken as it is. Once is
/// enough unless rounding cuts through a neck narrower than the tool, which can leave a notch the
/// next round fills.
const MAX_ROUNDS: usize = 4;

/// How much rounder than the tool the corners are made, mm. Rounded to the tool's radius exactly,
/// the tool's own inward offset of a flattened corner would collapse it into a point, which the
/// offset handles slowly and badly; a hair rounder, each corner only shrinks. The fit is the same:
/// the tool still cuts the pocket as it is, and the plug's corners are rounder still.
const ROUNDER: f64 = 0.05;

/// The straight-sided inlay's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct StraightInlaySpec {
    /// The radius of the smallest tool that cuts the walls, mm.
    pub tool_radius: f64,
    /// The gap between the plug and the pocket's walls, on each side, mm.
    pub clearance: f64,
    /// Background around the plug, mm.
    pub margin: f64,
    /// The sheet the plug is cut from, its lower-left and upper-right corners: with one, the plug's
    /// background runs out to its edges in place of the margin.
    pub sheet: Option<(Vec2, Vec2)>,
    /// Whether the plug is cut: without it, its background and the checks on it are left out.
    pub with_plug: bool,
    /// The flattening step for the rounded corners, mm.
    pub step: f64,
}

/// A straight-sided inlay's two cuts, each a set of regions to pocket.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StraightInlay {
    /// The pocket: the shapes, every corner rounded to at least the tool's radius.
    pub pocket: Vec<Region>,
    /// The plug's background: the margin box (or the sheet) less the mirrored plug, and the plug's
    /// mirrored holes less the pieces standing in them. Pocketing it leaves the plug standing.
    pub background: Vec<Region>,
    /// The plug itself, mirrored: the pocket shrunk by the clearance.
    pub plug: Vec<Region>,
    /// The narrowest gap between two pieces of the plug, when it is narrower than the tool: the
    /// background there cannot be cleared, and the plug cannot seat.
    pub narrow_gap: Option<f64>,
    /// How many drawn shapes rounding left out: each narrower everywhere than the tool.
    pub dropped_shapes: usize,
    /// How many holes rounding filled: each narrower everywhere than the tool.
    pub dropped_holes: usize,
}

/// Why a straight-sided inlay cannot be cut.
#[derive(Debug, Clone, PartialEq)]
pub enum StraightInlayError {
    /// A number is not one: the radius and the step must be positive, the clearance and the margin
    /// 0 or more, each finite.
    Invalid,
    /// The tool fits in none of the shapes.
    ToolTooLarge,
    /// The clearance shrinks the plug to nothing.
    NoPlug,
    /// The margin round the plug is no wider than the tool: the tool can't go round it.
    MarginNarrow {
        /// The margin asked for, mm.
        margin: f64,
        /// The tool's diameter, mm.
        tool: f64,
    },
    /// The sheet the background runs out to does not hold the plug.
    PlugOffSheet,
    /// The plug stands closer to the sheet's edge than the tool is wide.
    NearSheetEdge {
        /// How far the plug stands from the nearest edge, mm.
        gap: f64,
        /// The tool's diameter, mm.
        tool: f64,
    },
}

impl std::fmt::Display for StraightInlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str(
                "straight inlay: need a positive tool radius and step, and a clearance and a margin of 0 or more",
            ),
            Self::ToolTooLarge => f.write_str(
                "straight inlay: the tool is too large for every selected area",
            ),
            Self::NoPlug => f.write_str(
                "straight inlay: the clearance leaves no plug: give it a smaller clearance",
            ),
            Self::MarginNarrow { margin, tool } => write!(
                f,
                "straight inlay: the {margin:.2} mm margin round the plug is not wider than the {tool:.2} mm tool, which could not go round the plug: give it a wider margin"
            ),
            Self::PlugOffSheet => f.write_str(
                "straight inlay: the plug's background runs to the sheet's edges, but the shapes are not on the sheet: set the job's material to hold them",
            ),
            Self::NearSheetEdge { gap, tool } => write!(
                f,
                "straight inlay: the plug stands {gap:.2} mm from the sheet's edge, closer than the {tool:.2} mm tool is wide, which could not go round it: move the shapes in, or clear a margin in place of the sheet"
            ),
        }
    }
}

impl std::error::Error for StraightInlayError {}

/// The straight-sided inlay of `regions`: the pocket, and the plug's background to pocket round
/// the mirrored plug.
// The checks below are negated comparisons: `!(a && b && …)` refuses NaN too.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn straight_inlay(
    regions: &[Region],
    spec: &StraightInlaySpec,
) -> Result<StraightInlay, StraightInlayError> {
    let r = spec.tool_radius;
    let c = spec.clearance;
    if !(r > 0.0
        && r.is_finite()
        && c >= 0.0
        && c.is_finite()
        && spec.margin >= 0.0
        && spec.margin.is_finite()
        && spec.step > 0.0
        && spec.step.is_finite())
    {
        return Err(StraightInlayError::Invalid);
    }
    if regions.is_empty() {
        return Ok(StraightInlay::default());
    }
    let (x0, _, x1, _) = bbox(regions);
    let cx = (x0 + x1) / 2.0;
    // Each shape on its own, the pocket and the plug from one exact shape.
    let mut out = StraightInlay::default();
    for shape in regions {
        let (rounded, shrunk) = rounded_and_shrunk(
            &shape.outer,
            &shape.holes,
            r + ROUNDER,
            c,
            MAX_ROUNDS,
            spec.step,
        );
        let rounded = regions_of(rounded);
        if rounded.is_empty() {
            out.dropped_shapes += 1;
        }
        let kept: usize = rounded.iter().map(|p| p.holes.len()).sum();
        out.dropped_holes += shape.holes.len().saturating_sub(kept);
        out.pocket.extend(rounded);
        out.plug
            .extend(regions_of(shrunk).iter().map(|p| mirrored(p, cx)));
    }
    if out.pocket.is_empty() {
        return Err(StraightInlayError::ToolTooLarge);
    }
    if !spec.with_plug {
        out.plug.clear();
        return Ok(out);
    }
    if out.plug.is_empty() {
        return Err(StraightInlayError::NoPlug);
    }
    let tool = 2.0 * r;
    // The plug can stand past the drawn shapes where their concave corners are rounded, so the
    // box is the plug's own.
    let (px0, py0, px1, py1) = bbox(&out.plug);
    let (lo, hi) = match spec.sheet {
        None => {
            if !(spec.margin > tool) {
                return Err(StraightInlayError::MarginNarrow {
                    margin: spec.margin,
                    tool,
                });
            }
            (
                Vec2::new(px0 - spec.margin, py0 - spec.margin),
                Vec2::new(px1 + spec.margin, py1 + spec.margin),
            )
        }
        Some((lo, hi)) => {
            if !(lo.x.is_finite()
                && lo.y.is_finite()
                && hi.x.is_finite()
                && hi.y.is_finite()
                && lo.x <= px0
                && lo.y <= py0
                && px1 <= hi.x
                && py1 <= hi.y)
            {
                return Err(StraightInlayError::PlugOffSheet);
            }
            let gap = (px0 - lo.x).min(py0 - lo.y).min(hi.x - px1).min(hi.y - py1);
            if !(gap > tool) {
                return Err(StraightInlayError::NearSheetEdge { gap, tool });
            }
            (lo, hi)
        }
    };
    let rect = Ring::new(vec![
        Vec2::new(lo.x, lo.y),
        Vec2::new(hi.x, lo.y),
        Vec2::new(hi.x, hi.y),
        Vec2::new(lo.x, hi.y),
    ]);
    // The background is the box less the plug: the plug's loops turned the other way, so each
    // piece is a hole in the box, or in the plug's hole it stands in, and each of the plug's holes
    // is cleared round the pieces standing in it.
    let mut loops = vec![rect];
    loops.extend(
        out.plug
            .iter()
            .flat_map(Region::loops)
            .map(|l| Ring::new(l.iter().rev().copied().collect())),
    );
    out.background = regions_of(loops);
    // The tool goes between two pieces of the plug only where they stand its width apart.
    out.narrow_gap = narrowest_gap(&out.plug, tool);
    Ok(out)
}

/// Loops as regions: each anticlockwise loop an outer one, and each clockwise loop a hole in the
/// smallest outer loop round it.
fn regions_of(loops: Vec<Ring<Vec2>>) -> Vec<Region> {
    let (outers, holes): (Vec<Ring<Vec2>>, Vec<Ring<Vec2>>) =
        loops.into_iter().partition(|l| signed_area(l) > 0.0);
    let mut regions: Vec<Region> = outers
        .into_iter()
        .map(|outer| Region {
            outer,
            holes: Vec::new(),
        })
        .collect();
    for hole in holes {
        let Some(at) = hole.iter().next().copied() else {
            continue;
        };
        let round = regions
            .iter_mut()
            .filter(|r| r.outer.contains(at))
            .min_by(|a, b| signed_area(&a.outer).total_cmp(&signed_area(&b.outer)));
        if let Some(region) = round {
            region.holes.push(hole);
        }
    }
    regions
}

/// `region` mirrored about the vertical line `x = cx`, its loops turning the way they did.
fn mirrored(region: &Region, cx: f64) -> Region {
    let mirror = |l: &Ring<Vec2>| {
        Ring::new(
            l.iter()
                .rev()
                .map(|q| Vec2::new(2.0 * cx - q.x, q.y))
                .collect(),
        )
    };
    Region {
        outer: mirror(&region.outer),
        holes: region.holes.iter().map(mirror).collect(),
    }
}

/// The box round the regions' outer loops, as `(x0, y0, x1, y1)`.
fn bbox(regions: &[Region]) -> (f64, f64, f64, f64) {
    let b: Aabb2 = regions
        .iter()
        .flat_map(|r| r.outer.iter().copied())
        .collect();
    (b.min.x, b.min.y, b.max.x, b.max.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f64 = 0.05;
    /// The flattening's chord error at this step on a 3 mm arc, with room for rounding.
    const TOL: f64 = 0.005;

    /// The area the regions fill: their outer loops less their holes.
    fn total_area(regions: &[Region]) -> f64 {
        regions
            .iter()
            .map(|r| {
                signed_area(&r.outer).abs()
                    - r.holes.iter().map(|h| signed_area(h).abs()).sum::<f64>()
            })
            .sum()
    }

    fn poly(points: &[(f64, f64)]) -> Ring<Vec2> {
        Ring::new(points.iter().map(|&(x, y)| Vec2::new(x, y)).collect())
    }

    fn shape(points: &[(f64, f64)]) -> Region {
        Region {
            outer: poly(points),
            holes: Vec::new(),
        }
    }

    fn spec(r: f64, c: f64) -> StraightInlaySpec {
        StraightInlaySpec {
            tool_radius: r,
            clearance: c,
            margin: 10.0,
            sheet: None,
            with_plug: true,
            step: STEP,
        }
    }

    fn contains(regions: &[Region], p: Vec2) -> bool {
        regions.iter().any(|r| r.contains(p))
    }

    fn edge_distance(regions: &[Region], p: Vec2) -> f64 {
        regions
            .iter()
            .map(|r| r.edge_distance(p))
            .fold(f64::INFINITY, f64::min)
    }

    /// `regions` offset by `d`, inward when positive, each on its own: one offset, as the
    /// toolpath makes them. (Offset again, an offset's flattened corner of radius near 0 makes a
    /// knot of slivers.)
    fn offset(regions: &[Region], d: f64) -> Vec<Region> {
        regions
            .iter()
            .flat_map(|s| regions_of(crate::offset::inset(&s.outer, &s.holes, d, STEP)))
            .collect()
    }

    /// How far `p` is from the area `regions` fill: 0 inside.
    fn distance(regions: &[Region], p: Vec2) -> f64 {
        if contains(regions, p) {
            0.0
        } else {
            edge_distance(regions, p)
        }
    }

    fn points(regions: &[Region]) -> impl Iterator<Item = Vec2> + '_ {
        regions
            .iter()
            .flat_map(|r| r.loops().flat_map(|l| l.iter().copied()))
    }

    /// The claims the toolpath rests on, for `shapes` cut with radius `r` and clearance `c`:
    /// - the tool reaches all of the pocket: every point of its outline is within `r` of where
    ///   the tool's centre can go;
    /// - clearing round the plug cuts everything closer to the pocket's wall than the clearance,
    ///   mirrored, and nothing of the plug itself, so the plug seats with the clearance all round.
    fn assert_fits(shapes: &[Region], r: f64, c: f64) -> StraightInlay {
        let out = straight_inlay(shapes, &spec(r, c)).unwrap();
        let centres = offset(&out.pocket, r);
        assert!(!centres.is_empty());
        for p in points(&out.pocket) {
            let d = distance(&centres, p);
            assert!(
                d <= r + TOL,
                "the tool does not reach {p:?} in the pocket: {d}"
            );
        }
        let (x0, _, x1, _) = bbox(shapes);
        let cx = (x0 + x1) / 2.0;
        let round_plug = offset(&out.background, r);
        assert!(!round_plug.is_empty());
        let near_wall: Vec<Region> = offset(&out.pocket, c - 2.0 * TOL)
            .iter()
            .map(|t| mirrored(t, cx))
            .collect();
        for p in points(&near_wall) {
            let d = distance(&round_plug, p);
            assert!(
                d <= r + TOL,
                "{p:?}, within the clearance of the wall, is left standing: {d}"
            );
        }
        for p in points(&out.plug) {
            let d = distance(&round_plug, p);
            assert!(d >= r - TOL, "the plug is cut into at {p:?}: {d}");
        }
        out
    }

    #[test]
    fn a_square_pocket_and_plug_fit_with_the_clearance_round_them() {
        let square = shape(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)]);
        let out = assert_fits(&[square], 3.0, 0.1);
        // Four corners rounded a hair past the 3 mm tool: (4 - pi) r^2 less than the square.
        let r = 3.0 + ROUNDER;
        let want = 1600.0 - (4.0 - std::f64::consts::PI) * r * r;
        assert!(
            (total_area(&out.pocket) - want).abs() < 0.05,
            "{}",
            total_area(&out.pocket)
        );
        assert_eq!(out.narrow_gap, None);
        // The background is the margin box less the plug.
        assert_eq!(out.background.len(), 1);
        assert_eq!(out.background[0].holes.len(), 1);
    }

    #[test]
    fn an_l_is_cut_past_its_concave_corner_by_no_more_than_the_rounding() {
        let l = shape(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 15.0),
            (15.0, 15.0),
            (15.0, 40.0),
            (0.0, 40.0),
        ]);
        let r = 3.0;
        let out = assert_fits(std::slice::from_ref(&l), r, 0.1);
        let most = (r + ROUNDER) * (2f64.sqrt() - 1.0) + TOL;
        for p in out.pocket.iter().flat_map(|t| t.outer.iter().copied()) {
            if !l.contains(p) {
                let past = l.edge_distance(p);
                assert!(past <= most, "the pocket strays {past} past the L at {p:?}");
            }
        }
    }

    #[test]
    fn a_shape_with_a_hole_keeps_its_island_and_clears_the_plugs_hole() {
        let ring = Region {
            outer: poly(&[(0.0, 0.0), (50.0, 0.0), (50.0, 50.0), (0.0, 50.0)]),
            holes: vec![poly(&[
                (15.0, 15.0),
                (15.0, 35.0),
                (35.0, 35.0),
                (35.0, 15.0),
            ])],
        };
        let out = assert_fits(&[ring], 3.0, 0.1);
        assert_eq!(out.pocket.len(), 1);
        assert_eq!(out.pocket[0].holes.len(), 1, "the island stays");
        // The plug's hole is background too, to be cleared.
        assert_eq!(out.background.len(), 2);
    }

    #[test]
    fn two_close_shapes_keep_the_wood_between_their_pockets() {
        let a = shape(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]);
        let b = shape(&[(24.0, 0.0), (44.0, 0.0), (44.0, 20.0), (24.0, 20.0)]);
        let out = straight_inlay(&[a, b], &spec(3.0, 0.1)).unwrap();
        assert_eq!(out.pocket.len(), 2, "two pockets, not one");
        // The plug's pieces stand 4.2 mm apart, narrower than the 6 mm tool: what is between
        // them can't be cleared, and the toolpath says so.
        let gap = out.narrow_gap.expect("too narrow to clear");
        assert!((gap - 4.2).abs() < 0.01, "{gap}");
    }

    #[test]
    fn two_shapes_a_tool_apart_fit_as_two() {
        let a = shape(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]);
        let b = shape(&[(27.0, 0.0), (47.0, 0.0), (47.0, 20.0), (27.0, 20.0)]);
        let out = assert_fits(&[a, b], 3.0, 0.1);
        assert_eq!((out.pocket.len(), out.plug.len()), (2, 2));
        assert_eq!(out.narrow_gap, None);
    }

    #[test]
    fn a_neck_narrower_than_the_tool_is_rounded_until_the_plug_fits() {
        // Two blocks joined by a 4 mm neck, which a 6 mm tool cannot go down.
        let dumbbell = shape(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 8.0),
            (40.0, 8.0),
            (40.0, 0.0),
            (60.0, 0.0),
            (60.0, 20.0),
            (40.0, 20.0),
            (40.0, 12.0),
            (20.0, 12.0),
            (20.0, 20.0),
            (0.0, 20.0),
        ]);
        let out = assert_fits(&[dumbbell], 3.0, 0.1);
        assert_eq!(out.pocket.len(), 2, "the neck is too narrow to pocket");
    }

    #[test]
    fn a_plug_with_no_clearance_is_the_pocket_mirrored() {
        let square = shape(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)]);
        let out = assert_fits(&[square], 3.0, 0.0);
        assert!((total_area(&out.plug) - total_area(&out.pocket)).abs() < 1e-6);
    }

    #[test]
    fn unworkable_numbers_and_a_sheet_too_small_are_refused() {
        let square = shape(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)]);
        let s = std::slice::from_ref(&square);
        for bad in [
            spec(0.0, 0.1),
            spec(f64::NAN, 0.1),
            spec(3.0, -0.1),
            spec(3.0, f64::INFINITY),
            StraightInlaySpec {
                margin: -1.0,
                ..spec(3.0, 0.1)
            },
            StraightInlaySpec {
                step: 0.0,
                ..spec(3.0, 0.1)
            },
        ] {
            assert_eq!(
                straight_inlay(s, &bad),
                Err(StraightInlayError::Invalid),
                "{bad:?}"
            );
        }
        let small = StraightInlaySpec {
            sheet: Some((Vec2::new(5.0, 0.0), Vec2::new(100.0, 100.0))),
            ..spec(3.0, 0.1)
        };
        assert_eq!(
            straight_inlay(s, &small),
            Err(StraightInlayError::PlugOffSheet)
        );
        let sheet = StraightInlaySpec {
            sheet: Some((Vec2::new(-10.0, -10.0), Vec2::new(100.0, 100.0))),
            ..spec(3.0, 0.1)
        };
        let out = straight_inlay(s, &sheet).unwrap();
        assert_eq!(
            out.background[0]
                .outer
                .iter()
                .copied()
                .collect::<Aabb2>()
                .max,
            Vec2::new(100.0, 100.0)
        );
    }

    #[test]
    fn no_shapes_make_no_cuts() {
        assert_eq!(
            straight_inlay(&[], &spec(3.0, 0.1)),
            Ok(StraightInlay::default())
        );
    }

    fn square(x: f64, y: f64, side: f64) -> Ring<Vec2> {
        poly(&[(x, y), (x + side, y), (x + side, y + side), (x, y + side)])
    }

    /// A shape standing in another's hole: its plug piece stands in the other's plug hole, and the
    /// hole is cleared round it, not over it.
    #[test]
    fn a_shape_in_anothers_hole_keeps_its_plug() {
        let frame = Region {
            outer: square(0.0, 0.0, 80.0),
            holes: vec![Ring::new(
                square(10.0, 10.0, 60.0).iter().rev().copied().collect(),
            )],
        };
        let island = Region {
            outer: square(30.0, 30.0, 20.0),
            holes: Vec::new(),
        };
        let out = assert_fits(&[frame, island], 3.0, 0.1);
        assert_eq!(out.plug.len(), 2);
        // The island's plug piece, mirrored about x = 40, still at (30..50, 30..50).
        let middle = Vec2::new(40.0, 40.0);
        assert!(contains(&out.plug, middle));
        assert!(
            !contains(&out.background, middle),
            "the island's plug is cleared away"
        );
        assert!(
            contains(&out.background, Vec2::new(40.0, 20.0)),
            "the hole round it is cleared"
        );
        assert!(
            contains(&out.background, Vec2::new(-5.0, 40.0)),
            "and the margin"
        );
    }

    /// The tool must go round the plug: a margin, or a gap to the sheet's edge, no wider than the
    /// tool is refused.
    #[test]
    fn a_margin_or_sheet_edge_too_close_for_the_tool_is_refused() {
        let l = shape(&[
            (0.0, 0.0),
            (60.0, 0.0),
            (60.0, 20.0),
            (20.0, 20.0),
            (20.0, 60.0),
            (0.0, 60.0),
        ]);
        let s = std::slice::from_ref(&l);
        for margin in [0.0, 4.0, 6.0] {
            let narrow = StraightInlaySpec {
                margin,
                ..spec(3.0, 0.1)
            };
            assert_eq!(
                straight_inlay(s, &narrow),
                Err(StraightInlayError::MarginNarrow { margin, tool: 6.0 })
            );
            // Only the pocket: no plug to go round.
            let pocket = StraightInlaySpec {
                with_plug: false,
                ..narrow
            };
            let out = straight_inlay(s, &pocket).unwrap();
            assert!(out.background.is_empty() && out.plug.is_empty() && !out.pocket.is_empty());
        }
        let edge = StraightInlaySpec {
            sheet: Some((Vec2::new(-4.0, -50.0), Vec2::new(200.0, 200.0))),
            ..spec(3.0, 0.1)
        };
        match straight_inlay(s, &edge) {
            Err(StraightInlayError::NearSheetEdge { gap, tool }) => {
                assert!((gap - 4.1).abs() < 0.01 && tool == 6.0, "{gap} {tool}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// A tool too large for every shape is refused, run to the sheet's edge too; a clearance that
    /// shrinks the plug away is refused.
    #[test]
    fn a_tool_too_large_for_every_shape_is_refused() {
        let small = [shape(&[(2.0, 2.0), (6.05, 2.0), (6.05, 6.05), (2.0, 6.05)])];
        assert_eq!(
            straight_inlay(&small, &spec(3.0, 0.1)),
            Err(StraightInlayError::ToolTooLarge)
        );
        let sheet = StraightInlaySpec {
            sheet: Some((Vec2::new(-100.0, -100.0), Vec2::new(100.0, 100.0))),
            ..spec(3.0, 0.1)
        };
        assert_eq!(
            straight_inlay(&small, &sheet),
            Err(StraightInlayError::ToolTooLarge)
        );
        let square = [shape(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)])];
        assert_eq!(
            straight_inlay(&square, &spec(3.0, 11.0)),
            Err(StraightInlayError::NoPlug)
        );
    }

    /// Shapes and holes narrower than the tool are rounded away, and counted.
    #[test]
    fn shapes_and_holes_rounded_away_are_counted() {
        let big = Region {
            outer: square(0.0, 0.0, 50.0),
            holes: vec![
                Ring::new(square(10.0, 10.0, 5.0).iter().rev().copied().collect()),
                Ring::new(square(25.0, 25.0, 15.0).iter().rev().copied().collect()),
            ],
        };
        let tiny = Region {
            outer: square(60.0, 0.0, 5.0),
            holes: Vec::new(),
        };
        let out = straight_inlay(&[big, tiny], &spec(3.0, 0.1)).unwrap();
        assert_eq!((out.dropped_shapes, out.dropped_holes), (1, 1));
        assert_eq!((out.pocket.len(), out.pocket[0].holes.len()), (1, 1));
    }
}
