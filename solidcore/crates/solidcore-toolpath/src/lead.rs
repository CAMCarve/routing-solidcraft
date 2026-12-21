//! Coming onto a cut and leaving it from the waste beside it, so the tool never marks the part
//! where it goes in: the run in (and out) at the side of the cut that is thrown away. No
//! upstream counterpart (Carvepath always entered on the cut itself).

use cad_geom::vec_geom::Vec2Geom;
use cad_geom::{det, ring::Ring};
use cad_values::Vec2;

use super::region::{seg_dist, Region};

/// The shape of the run onto a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LeadShape {
    /// None: the tool goes in on the cut.
    #[default]
    None,
    /// A straight line, meeting the cut at an angle.
    Straight,
    /// A curve that runs into the cut without a corner.
    Arc,
}

/// How the tool comes onto a cut, and whether it leaves the same way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeadSpec {
    /// Straight, curved or none.
    pub shape: LeadShape,
    /// How far the tool runs before it is on the cut, mm.
    pub length: f64,
    /// Straight: the angle it meets the cut at, degrees.
    pub angle_deg: f64,
    /// Curved: the curve's radius, mm.
    pub radius: f64,
    /// Leave the cut the same way.
    pub out: bool,
}

impl Default for LeadSpec {
    fn default() -> Self {
        LeadSpec {
            shape: LeadShape::None,
            length: 5.0,
            angle_deg: 45.0,
            radius: 3.0,
            out: false,
        }
    }
}

impl LeadSpec {
    /// Whether the numbers the shape reads make a run.
    pub(crate) fn sound(&self) -> bool {
        let length = self.length > 0.0 && self.length.is_finite();
        match self.shape {
            LeadShape::None => true,
            LeadShape::Straight => length && self.angle_deg > 0.0 && self.angle_deg <= 90.0,
            LeadShape::Arc => length && self.radius > 0.0 && self.radius.is_finite(),
        }
    }
}

/// The shares of the asked size a lead is tried at, until one fits.
const SHARES: [f64; 4] = [1.0, 0.75, 0.5, 0.25];
/// How far apart a lead is checked against the part, mm, and the most places.
const CHECK_STEP: f64 = 0.25;
const MAX_CHECKS: usize = 1 << 14;
/// How close to a boundary counts as on it, mm: a lead's attachment point sits right on the cut,
/// and a sample a hair off it is still the cut, not the part.
const ON_BOUNDARY: f64 = 1e-9;
/// The longest side of a curved lead's chords, mm.
const CHORD: f64 = 0.15;
/// The most chords a curved lead has.
const MAX_CHORDS: usize = 1 << 10;

/// The run onto a cut at `at`, the tool then going `along` (a unit vector), from the side
/// `waste` (a unit vector square to it) points to: from its outer end to `at`. The run off a cut
/// is this one turned round, for the way opposite.
fn lead_at(at: Vec2, along: Vec2, waste: Vec2, p: &LeadSpec, share: f64) -> Vec<Vec2> {
    let place = |back: f64, off: f64| {
        Vec2::new(
            at.x - along.x * back + waste.x * off,
            at.y - along.y * back + waste.y * off,
        )
    };
    let length = p.length * share;
    match p.shape {
        LeadShape::None => Vec::new(),
        LeadShape::Straight => {
            let a = p.angle_deg.to_radians();
            vec![place(length * det::cos(a), length * det::sin(a)), at]
        }
        LeadShape::Arc => {
            // A quarter turn at most, and what is left of the length straight before it.
            let r = p.radius * share;
            let quarter = std::f64::consts::FRAC_PI_2;
            let turn = (length / r).min(quarter);
            let straight = length - turn * r;
            let n = (turn * r / CHORD).ceil().clamp(4.0, MAX_CHORDS as f64) as usize;
            let on = |t: f64| place(r * det::sin(t), r * (1.0 - det::cos(t)));
            let mut out = Vec::with_capacity(n + 2);
            if straight > 1e-9 {
                let (c, s) = (det::cos(turn), det::sin(turn));
                out.push(place(r * s + straight * c, r * (1.0 - c) + straight * s));
            }
            out.extend((1..=n).rev().map(|k| on(turn * k as f64 / n as f64)));
            out.push(at);
            out
        }
    }
}

/// What a lead must keep clear of: the parts being cut, as far from them as the cut itself is.
pub(crate) struct Keep<'a> {
    /// The outlines to stay away from.
    pub parts: &'a [Region],
    /// The lines to stay away from (open cuts).
    pub lines: &'a [Vec<Vec2>],
    /// The stretches of the cut the bridges leave: a lead keeps clear of these too, so it never
    /// cuts the material a bridge leaves holding the part. Empty where there are no bridges.
    pub bridges: &'a [Vec<Vec2>],
    /// How far a lead's centre stays from a bridge's stretch, mm: the kerf's own width, so the
    /// lead's kerf never reaches the cut's line where a bridge is.
    pub bridge_distance: f64,
    /// The area the tool must stay in, for a cut inside an outline.
    pub within: Option<&'a Region>,
    /// How far the tool's centre stays from all of them, mm.
    pub distance: f64,
    /// A point on a part's boundary counts as clear, not in it. The laser's cut on the line
    /// attaches its lead right on the boundary, and the even-odd ray reads a boundary point as
    /// inside on some edges; the stand-off cuts (Profile's, the laser's outside and inside) keep
    /// their boundary points blocked, so this is off for them.
    pub boundary_is_clear: bool,
}

impl Keep<'_> {
    /// Whether the tool's centre may be at `q`.
    pub(crate) fn clear(&self, q: Vec2) -> bool {
        let need = self.distance - 0.01;
        if let Some(r) = self.within {
            if !r.contains(q) || r.edge_distance(q) < need {
                return false;
            }
        }
        let near = |l: &Ring<Vec2>| {
            let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
            for p in l {
                lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            let reach = need.max(0.0);
            q.x >= lo.x - reach && q.x <= hi.x + reach && q.y >= lo.y - reach && q.y <= hi.y + reach
        };
        // A point counts as in a part when the ray reads it inside and it is not on the boundary
        // (or the boundary is allowed); a point near a boundary is also in, as far as `need`
        // reaches.
        let part = |r: &Region| {
            let in_part =
                r.contains(q) && !(self.boundary_is_clear && r.edge_distance(q) <= ON_BOUNDARY);
            near(&r.outer) && (in_part || r.edge_distance(q) < need)
        };
        let line = |l: &Vec<Vec2>| {
            l.iter()
                .zip(l.iter().skip(1))
                .any(|(a, b)| seg_dist(q, *a, *b) < need)
        };
        // A bridge's stretch blocks a lead within its own width: the lead's kerf then never
        // reaches the cut's line where the bridge is, and the bridge keeps its material.
        let bridge = |l: &Vec<Vec2>| {
            l.iter()
                .zip(l.iter().skip(1))
                .any(|(a, b)| seg_dist(q, *a, *b) < self.bridge_distance)
        };
        !self.parts.iter().any(part)
            && !self.lines.iter().any(line)
            && !self.bridges.iter().any(bridge)
    }

    /// Whether the tool's centre may run along `path`.
    pub(crate) fn runs_clear(&self, path: &[Vec2]) -> bool {
        path.iter().zip(path.iter().skip(1)).all(|(a, b)| {
            let n = (a.dist(*b) / CHECK_STEP)
                .ceil()
                .clamp(1.0, MAX_CHECKS as f64) as usize;
            (0..=n).all(|k| {
                let t = k as f64 / n as f64;
                self.clear(Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t))
            })
        })
    }
}

/// A lead as it fits: its points ending on the cut, and whether it is as long as asked.
pub(crate) struct Fitted {
    pub path: Vec<Vec2>,
    pub whole: bool,
}

/// The longest run onto the cut at `at` that keeps clear, of the one asked and shorter ones.
/// `None` when even the shortest would not.
pub(crate) fn fitted(
    at: Vec2,
    along: Vec2,
    waste: Vec2,
    p: &LeadSpec,
    keep: &Keep,
) -> Option<Fitted> {
    SHARES.iter().find_map(|&share| {
        let path = lead_at(at, along, waste, p, share);
        (path.len() >= 2 && keep.runs_clear(&path)).then_some(Fitted {
            path,
            whole: share >= 1.0,
        })
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn leads_end_on_the_cut_at_their_angle_and_length() {
        let (along, waste) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        let p = LeadSpec {
            shape: LeadShape::Straight,
            length: 10.0,
            angle_deg: 30.0,
            ..LeadSpec::default()
        };
        let l = lead_at(Vec2::ZERO, along, waste, &p, 1.0);
        let start = l.first().unwrap();
        assert!((start.x + 10.0 * 0.75f64.sqrt()).abs() < 1e-9 && (start.y - 5.0).abs() < 1e-9);
        assert_eq!(l.last(), Some(&Vec2::ZERO));

        // A curve of radius 4 over its quarter turn and 2 mm more straight down to it.
        let quarter = 4.0 * std::f64::consts::FRAC_PI_2;
        let p = LeadSpec {
            shape: LeadShape::Arc,
            length: quarter + 2.0,
            radius: 4.0,
            ..LeadSpec::default()
        };
        let l = lead_at(Vec2::ZERO, along, waste, &p, 1.0);
        let start = l.first().unwrap();
        assert!(
            (start.x + 4.0).abs() < 1e-9 && (start.y - 6.0).abs() < 1e-9,
            "{start:?}"
        );
        let long: f64 = l
            .iter()
            .zip(l.iter().skip(1))
            .map(|(a, b)| a.dist(*b))
            .sum();
        assert!((long - p.length).abs() < 0.01, "{long}");
        // It runs into the cut without a corner.
        let before = l.get(l.len() - 2).unwrap();
        assert!(before.y.abs() < 0.01 * before.x.abs() + 0.003);
    }

    #[test]
    fn a_lead_keeps_clear_of_the_stretch_a_bridge_leaves() {
        // The bridge's stretch blocks a lead within the kerf's own width: within it the lead's
        // kerf would reach the material the bridge leaves holding the part, so the lead is
        // made shorter or left out, and clear of it the lead runs as asked.
        let keep = Keep {
            parts: &[],
            lines: &[],
            bridges: &[vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)]],
            bridge_distance: 0.2,
            within: None,
            distance: 0.0,
            boundary_is_clear: false,
        };
        assert!(!keep.clear(Vec2::new(5.0, 0.15)));
        assert!(!keep.clear(Vec2::new(5.0, 0.0)));
        assert!(keep.clear(Vec2::new(5.0, 0.25)));
        assert!(keep.clear(Vec2::new(-1.0, 5.0)));
    }
}
