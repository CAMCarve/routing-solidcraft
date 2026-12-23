//! V-carve inlay: the female pocket and the male plug, each a [`VCarveSpec`]'s work, the plug
//! mirrored about the shapes' vertical centre line so it seats where the pocket is.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`InlayParams`, `INLAY_PLUG_GAP`,
//! `inlay_plug_shift`, `inlay_male_regions`, `inlay`, `bbox`).
//!
//! | Rust                    | Upstream                 |
//! |-------------------------|--------------------------|
//! | [`InlaySpec`]           | `InlayParams`            |
//! | [`INLAY_PLUG_GAP`]      | `INLAY_PLUG_GAP`         |
//! | [`inlay_plug_shift`]    | `inlay_plug_shift`       |
//! | [`inlay_male_regions`]  | `inlay_male_regions`     |
//! | [`inlay`]               | `inlay`                  |
//! | [`InlayError`]          | the operation's `Error`  |
//!
//! Deviations: upstream's `[f64; 2]` points are [`Vec2`]s and its loops are [`Ring`]s. Upstream's
//! `inlay` returned the two parts as G-code-stage operations (with the ramp and the tool names
//! assembled by `vcarve_operations`); here [`inlay`] returns the two [`VCarveResult`]s — the
//! female pocket and the male plug with its z-shift applied — and the feature crate (P2) assembles
//! the operations, ramps the clearing and shifts the plug along X with [`inlay_plug_shift`] when
//! one toolpath cuts both parts. Upstream's `shift_x` moved an `Operation`'s moves; the feature
//! crate has the results' points to shift itself.
//!
//! Guards upstream had none of (the review's findings): an empty selection returns two empty
//! results instead of triangulating a margin box around no shapes — whose inverted bbox
//! overflowed the triangulation to `TooLarge`; non-finite depths or margin are refused by
//! `DepthsInvalid` instead of surfacing as another field's message; and `inlay_plug_shift` of no
//! shapes is 0 instead of -∞.

use cad_geom::ring::Ring;
use cad_values::Vec2;

use super::region::Region;
use super::vcarve::{vcarve_regions, VCarveError, VCarveResult, VCarveSpec, VCarveStats};

/// Room between the pocket and the plug when one toolpath cuts both, mm.
pub const INLAY_PLUG_GAP: f64 = 10.0;

/// The inlay operation's parameters: upstream's `InlayParams`. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct InlaySpec {
    /// Female pocket depth (flat depth of its V-carve), mm.
    pub pocket_depth: f64,
    /// Male start depth, mm: the male V-carve starts this far below the surface. The plug seats
    /// when its face is this deep in the pocket, so the gap under it is `pocket_depth` minus
    /// `start_depth`.
    pub start_depth: f64,
    /// How far the male carve goes below its start depth, mm.
    pub male_depth: f64,
    /// Background around the male plug, mm.
    pub margin: f64,
    /// The sheet the plug is cut from, its lower-left and upper-right corners: with one, the
    /// plug's background runs out to its edges in place of the margin (CAMCarve/routing#75).
    pub sheet: Option<(Vec2, Vec2)>,
}

impl Default for InlaySpec {
    /// Upstream's `InlayParams::default()`.
    fn default() -> Self {
        InlaySpec {
            pocket_depth: 5.0,
            start_depth: 2.5,
            male_depth: 5.0,
            margin: 5.0,
            sheet: None,
        }
    }
}

/// Why [`inlay`] refused its parameters or its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlayError {
    /// The depths or the margin do not fit: pocket depth > start depth ≥ 0, a positive male
    /// depth and a margin ≥ 0, each finite (the finiteness is the crate's: upstream passed an
    /// infinite margin or male depth on to the triangulation or to the V-carve's `validate`,
    /// which named the wrong field).
    DepthsInvalid,
    /// A V-carve of one of the parts refused; the message is the V-carve's own.
    VCarve(VCarveError),
    /// The sheet the plug's background runs out to is empty or not finite, or does not hold the
    /// shapes (CAMCarve/routing#75).
    PlugOffSheet,
}

impl std::fmt::Display for InlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InlayError::DepthsInvalid => f.write_str(
                "inlay: need pocket depth > start depth ≥ 0, a positive male depth and a margin ≥ 0",
            ),
            InlayError::VCarve(e) => write!(f, "{e}"),
            InlayError::PlugOffSheet => f.write_str(
                "inlay: the plug's background runs to the sheet's edges, but the shapes are not on the sheet: set the job's material to hold them",
            ),
        }
    }
}

impl std::error::Error for InlayError {}

/// The extent of the regions' outer loops: `(x0, y0, x1, y1)`.
fn bbox(regions: &[Region]) -> (f64, f64, f64, f64) {
    regions
        .iter()
        .flat_map(|r| r.outer.iter())
        .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, q| {
            (b.0.min(q.x), b.1.min(q.y), b.2.max(q.x), b.3.max(q.y))
        })
}

/// How far along +X an inlay that cuts both parts moves its plug, so the plug (and the block of
/// `margin` round it) clears the pocket by [`INLAY_PLUG_GAP`] instead of cutting over it. Of no
/// shapes it is 0: there is nothing to shift (upstream's bbox of nothing was inverted, and the
/// sum below would have been -∞).
pub fn inlay_plug_shift(regions: &[Region], margin: f64) -> f64 {
    if regions.is_empty() {
        return 0.0;
    }
    let (x0, _, x1, _) = bbox(regions);
    (x1 - x0) + margin + INLAY_PLUG_GAP
}

/// The male plug's background: a margin rectangle around the mirrored shapes, less the shapes;
/// the shapes' holes (counters) are background too. The mirror is about the shapes' vertical
/// centre line, so the plug lies where the pocket is.
pub fn inlay_male_regions(regions: &[Region], margin: f64) -> Vec<Region> {
    if regions.is_empty() {
        // No shapes, no plug background (upstream's bbox of nothing was inverted, and the
        // margin rectangle below would have been garbage).
        return Vec::new();
    }
    let (x0, y0, x1, y1) = bbox(regions);
    male_regions_in(
        regions,
        (
            Vec2::new(x0 - margin, y0 - margin),
            Vec2::new(x1 + margin, y1 + margin),
        ),
    )
}

/// The male plug's background run out to `sheet`'s edges in place of a margin (#75): the sheet
/// less the mirrored shapes. The mirror is about the shapes' own centre line, so the mirrored
/// shapes take the same box as the shapes, and that box must lie on the sheet.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn inlay_male_regions_to(
    regions: &[Region],
    sheet: (Vec2, Vec2),
) -> Result<Vec<Region>, InlayError> {
    if regions.is_empty() {
        return Ok(Vec::new());
    }
    let (lo, hi) = sheet;
    let (x0, y0, x1, y1) = bbox(regions);
    if !(lo.x.is_finite()
        && lo.y.is_finite()
        && hi.x.is_finite()
        && hi.y.is_finite()
        && lo.x <= x0
        && lo.y <= y0
        && x1 <= hi.x
        && y1 <= hi.y)
    {
        return Err(InlayError::PlugOffSheet);
    }
    Ok(male_regions_in(regions, sheet))
}

/// The plug's background inside the box `(lo, hi)`: the box less the mirrored shapes, and the
/// shapes' mirrored holes.
fn male_regions_in(regions: &[Region], (lo, hi): (Vec2, Vec2)) -> Vec<Region> {
    let (x0, _, x1, _) = bbox(regions);
    let cx = (x0 + x1) / 2.0;
    let mirror = |l: &[Vec2]| -> Vec<Vec2> {
        l.iter()
            .rev()
            .map(|q| Vec2::new(2.0 * cx - q.x, q.y))
            .collect()
    };
    let rect = vec![
        Vec2::new(lo.x, lo.y),
        Vec2::new(hi.x, lo.y),
        Vec2::new(hi.x, hi.y),
        Vec2::new(lo.x, hi.y),
    ];
    let mut out = vec![Region {
        outer: Ring::new(rect),
        holes: regions
            .iter()
            .map(|r| Ring::new(mirror(&r.outer)))
            .collect(),
    }];
    for r in regions {
        for h in &r.holes {
            out.push(Region {
                outer: Ring::new(mirror(h)),
                holes: Vec::new(),
            });
        }
    }
    out
}

/// V-carve inlay: the female pocket at `pocket_depth` and the male plug at `male_depth`, the
/// male's cuts shifted `start_depth` below the surface so its face seats that deep in the
/// pocket. Both under `base`'s bit and clearing settings.
// The check below is upstream's negated comparison: `!(a && b && …)` refuses NaN too (`a && b
// && …` would not), as in solidcore-kernel's sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn inlay(
    regions: &[Region],
    ip: &InlaySpec,
    base: &VCarveSpec,
) -> Result<(VCarveResult, VCarveResult), InlayError> {
    if !(ip.pocket_depth > 0.0
        && ip.pocket_depth.is_finite()
        && ip.start_depth >= 0.0
        && ip.start_depth.is_finite()
        && ip.start_depth < ip.pocket_depth
        && ip.male_depth > 0.0
        && ip.male_depth.is_finite()
        && ip.margin >= 0.0
        && ip.margin.is_finite())
    {
        return Err(InlayError::DepthsInvalid);
    }
    if regions.is_empty() {
        // Nothing to carve: two empty results. Upstream triangulated a margin box around no
        // shapes, whose inverted bbox overflowed to `Triangulation(TooLarge)` (the review's
        // finding); the parameter check above runs first, so bad depths are still refused.
        let empty = || VCarveResult {
            passes: Vec::new(),
            clearing: Vec::new(),
            cleared: Vec::new(),
            loops: Vec::new(),
            stats: VCarveStats::default(),
        };
        return Ok((empty(), empty()));
    }
    let fp = VCarveSpec {
        max_depth: ip.pocket_depth,
        ..base.clone()
    };
    let female = vcarve_regions(regions, &fp).map_err(InlayError::VCarve)?;

    let mp = VCarveSpec {
        max_depth: ip.male_depth,
        start_depth: ip.start_depth,
        ..base.clone()
    };
    let male_regions = match ip.sheet {
        Some(sheet) => inlay_male_regions_to(regions, sheet)?,
        None => inlay_male_regions(regions, ip.margin),
    };
    let mut male = vcarve_regions(&male_regions, &mp).map_err(InlayError::VCarve)?;
    // The male's V-carve starts this far below the surface: the plug seats when its face is
    // start_depth into the pocket. The clearing is there already, in layers from the surface.
    for pass in &mut male.passes {
        for q in pass.iter_mut() {
            q.z -= ip.start_depth;
        }
    }
    Ok((female, male))
}

#[cfg(test)]
mod tests {
    use super::{
        inlay, inlay_male_regions, inlay_male_regions_to, inlay_plug_shift, InlayError, InlaySpec,
    };
    use crate::ob::ob_regions;
    use crate::vcarve::{VCarveSpec, VCarveStats};

    #[test]
    fn inlay_female_and_mirrored_male() {
        // Ported from Carvepath's `inlay_female_and_mirrored_male`.
        let regions = ob_regions();
        let ip = InlaySpec {
            pocket_depth: 3.0,
            start_depth: 1.5,
            male_depth: 3.0,
            margin: 4.0,
            sheet: None,
        };
        let base = VCarveSpec {
            bit_angle_deg: 60.0,
            ..VCarveSpec::default()
        };
        let (female, male) = inlay(&regions, &ip, &base).unwrap();
        let fdeep = female.stats.deepest_mm;
        assert!(
            fdeep <= 3.0 + 1e-9 && fdeep > 2.0,
            "female flat depth 3: {fdeep}"
        );
        // The male never cuts above its start depth, and no deeper than start + male depth.
        for pass in male.passes.iter().chain(male.clearing.iter()) {
            for q in pass {
                assert!(q.z <= -1.5 + 1e-9 && q.z >= -4.5 - 1e-9, "male z {q:?}");
            }
        }
        // Mirrored: the male's background is the margin box minus the mirrored letters.
        let male_regions = inlay_male_regions(&regions, 4.0);
        assert_eq!(
            male_regions.len(),
            1 + 2,
            "background plus the two counters"
        );
        let (minx, maxx) = regions
            .iter()
            .flat_map(|r| r.outer.iter())
            .fold((f64::MAX, f64::MIN), |b, q| (b.0.min(q.x), b.1.max(q.x)));
        let cx = (minx + maxx) / 2.0;
        // The O (left in the original) is on the right in the mirror.
        let o_centroid_x =
            regions[0].outer.iter().map(|q| q.x).sum::<f64>() / regions[0].outer.len() as f64;
        let mirrored_o_x = male_regions[0].holes[0].iter().map(|q| q.x).sum::<f64>()
            / male_regions[0].holes[0].len() as f64;
        assert!((mirrored_o_x - (2.0 * cx - o_centroid_x)).abs() < 1e-6);
    }

    /// CAMCarve/routing#115: the plug's clearing goes down from the surface in layers of the depth
    /// asked, the start depth with them: 1.5 + 3 mm in layers of 1 mm at most is five of 0.9, and
    /// the first was 2.5 deep. The pocket has no start depth, and keeps its three of 1 mm.
    #[test]
    fn the_plugs_first_layer_is_no_deeper_than_the_others() {
        let ip = InlaySpec {
            pocket_depth: 3.0,
            start_depth: 1.5,
            male_depth: 3.0,
            margin: 12.0,
            sheet: None,
        };
        let tool = crate::ToolSpec {
            diameter: 2.0,
            pass_depth: 1.0,
            stepover_width: 0.8,
            ..Default::default()
        };
        let clearing = crate::vcarve::Clearing {
            pocket: crate::PocketSpec {
                tool,
                ..Default::default()
            },
            more: Vec::new(),
        };
        let layers = |zs: &mut dyn Iterator<Item = f64>| {
            let mut zs: Vec<f64> = zs.filter(|z| *z < -1e-9).collect();
            zs.sort_by(|a, b| b.total_cmp(a));
            zs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            zs
        };
        // As a pocket (each pass's last point is at its layer), and as the flat tool's own loops.
        for clearing in [Some(clearing), None] {
            let base = VCarveSpec {
                bit_angle_deg: 60.0,
                flat_tool_diameter: 2.0,
                stepdown: 1.0,
                clearing,
                ..VCarveSpec::default()
            };
            let (_, male) = inlay(&ob_regions(), &ip, &base).unwrap();
            let pockets = male.cleared.iter().flat_map(|t| &t.passes);
            let ends = pockets.filter_map(|p| p.moves.last()).map(|m| m.to.z);
            let loops = male.clearing.iter().filter_map(|p| p.last()).map(|q| q.z);
            let zs = layers(&mut ends.chain(loops));
            assert!((zs[0] + 0.9).abs() < 0.11, "the first layer: {zs:?}");
            let steps = std::iter::once(&0.0).chain(&zs).zip(&zs);
            for (above, z) in steps {
                assert!(above - z <= 1.0 + 1e-9, "{zs:?}");
            }
            assert!((zs[zs.len() - 1] + 4.5).abs() < 1e-9, "{zs:?}");
        }
    }

    #[test]
    fn inlay_rejects_start_deeper_than_pocket() {
        // Ported from Carvepath's `inlay_rejects_start_deeper_than_pocket`.
        let ip = InlaySpec {
            pocket_depth: 2.0,
            start_depth: 2.5,
            ..InlaySpec::default()
        };
        assert!(inlay(&ob_regions(), &ip, &VCarveSpec::default()).is_err());
    }

    #[test]
    fn inlay_refuses_depths_that_do_not_fit() {
        // Not ported from upstream: Carvepath had no tests for this refusal beyond
        // the ported one. Pins its message, and the NaN and infinity cases the crate's
        // finiteness adds (every comparison against a NaN is false, so the plain
        // `a && b && …` form would have let it through; upstream passed an infinite
        // margin or male depth on to the triangulation or to the V-carve's `validate`,
        // which named the wrong field — the review's findings).
        let msg =
            "inlay: need pocket depth > start depth ≥ 0, a positive male depth and a margin ≥ 0";
        let bad = |ip: InlaySpec| {
            assert_eq!(
                inlay(&ob_regions(), &ip, &VCarveSpec::default())
                    .unwrap_err()
                    .to_string(),
                msg
            );
        };
        bad(InlaySpec {
            pocket_depth: 0.0,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            start_depth: -0.1,
            ..InlaySpec::default()
        });
        // The start depth must be strictly less than the pocket depth; equal is refused.
        bad(InlaySpec {
            pocket_depth: 5.0,
            start_depth: 5.0,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            male_depth: 0.0,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            margin: -1.0,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            pocket_depth: f64::NAN,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            start_depth: f64::INFINITY,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            male_depth: f64::INFINITY,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            margin: f64::INFINITY,
            ..InlaySpec::default()
        });
        bad(InlaySpec {
            margin: f64::NAN,
            ..InlaySpec::default()
        });
    }

    #[test]
    fn an_empty_selection_gives_two_empty_results() {
        // Not ported from upstream: Carvepath triangulated a margin box around no shapes,
        // whose inverted bbox overflowed to `Triangulation(TooLarge)` (the review's
        // finding). An empty selection now gives two empty results; the plug shift of no
        // shapes is 0 instead of -∞, and the male regions of no shapes are none.
        let (female, male) = inlay(&[], &InlaySpec::default(), &VCarveSpec::default()).unwrap();
        assert!(female.passes.is_empty() && female.clearing.is_empty() && female.loops.is_empty());
        assert_eq!(female.stats, VCarveStats::default());
        assert!(male.passes.is_empty() && male.clearing.is_empty() && male.loops.is_empty());
        assert_eq!(male.stats, VCarveStats::default());
        assert_eq!(inlay_plug_shift(&[], 5.0), 0.0);
        assert!(inlay_male_regions(&[], 5.0).is_empty());
    }

    /// CAMCarve/routing#75: with a sheet, the plug's background is the sheet less the mirrored
    /// shapes, out to its edges; shapes off the sheet, or a sheet not finite, are refused.
    #[test]
    fn a_plugs_background_runs_to_the_sheets_edges() {
        use cad_values::Vec2;
        let regions = ob_regions();
        let around = |rs: &[crate::region::Region]| {
            rs.iter()
                .flat_map(|r| r.outer.iter())
                .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, q| {
                    (b.0.min(q.x), b.1.min(q.y), b.2.max(q.x), b.3.max(q.y))
                })
        };
        let (x0, y0, x1, y1) = around(&regions);
        let sheet = (
            Vec2::new(x0 - 30.0, y0 - 20.0),
            Vec2::new(x1 + 40.0, y1 + 25.0),
        );
        let to = inlay_male_regions_to(&regions, sheet).unwrap();
        let by_margin = inlay_male_regions(&regions, 4.0);
        // The same mirrored shapes cut out of it, the background now the whole sheet.
        assert_eq!(to.len(), by_margin.len());
        assert_eq!(
            around(&to[..1]),
            (sheet.0.x, sheet.0.y, sheet.1.x, sheet.1.y)
        );
        assert_eq!(to[0].holes, by_margin[0].holes);
        assert_eq!(to[1..], by_margin[1..]);
        // Through the inlay: the plug's cuts reach out past the margin's rectangle toward the
        // sheet's edges, never past them.
        let ip = InlaySpec {
            pocket_depth: 3.0,
            start_depth: 1.5,
            male_depth: 3.0,
            sheet: Some(sheet),
            ..InlaySpec::default()
        };
        let base = VCarveSpec {
            bit_angle_deg: 60.0,
            flat_tool_diameter: 6.0,
            ..VCarveSpec::default()
        };
        let (_, male) = inlay(&regions, &ip, &base).unwrap();
        let pts: Vec<_> = male.passes.iter().chain(&male.clearing).flatten().collect();
        let lowest_x = pts.iter().map(|q| q.x).fold(f64::MAX, f64::min);
        assert!(
            lowest_x < x0 - 20.0,
            "out toward the sheet's left edge: {lowest_x}"
        );
        for q in &pts {
            assert!(
                q.x >= sheet.0.x - 1e-9
                    && q.x <= sheet.1.x + 1e-9
                    && q.y >= sheet.0.y - 1e-9
                    && q.y <= sheet.1.y + 1e-9,
                "{q:?} off the sheet"
            );
        }
        // Off the sheet, or a sheet that is not finite: refused.
        for bad in [
            (Vec2::new(x0 + 1.0, y0 - 1.0), Vec2::new(x1 + 1.0, y1 + 1.0)),
            (Vec2::new(f64::NAN, y0 - 1.0), Vec2::new(x1 + 1.0, y1 + 1.0)),
        ] {
            assert_eq!(
                inlay(
                    &regions,
                    &InlaySpec {
                        sheet: Some(bad),
                        ..ip.clone()
                    },
                    &base
                )
                .err(),
                Some(InlayError::PlugOffSheet)
            );
        }
    }
}
