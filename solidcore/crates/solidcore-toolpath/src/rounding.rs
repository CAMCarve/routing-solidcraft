//! A square blank turned round on a rotary axis: it rotates under a flat end mill that stands over
//! the axis and moves along it, level by level, to a cylinder. The tool's flat end touches the
//! round along a line above the axis, so what it leaves is round, not faceted.
//!
//! Z 0 is the top of the blank with a face up; the axis runs along X through its middle.

use cad_geom::det;
use cad_values::{Vec2, Vec3};

use super::depth::pass_depths;
use super::offset::{ToolError, ToolSpec};
use super::{Move, Pass, Toolpath};

/// How far above a level's material the tool comes down quickly, mm.
const APPROACH: f64 = 1.0;
/// The most turns one rounding may take.
pub const MAX_TURNS: f64 = 200_000.0;
/// The biggest blank's side and length, mm.
const MAX_BLANK: f64 = 100_000.0;

/// The rounding's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct RoundingSpec {
    /// The end mill; its step-over is how far it moves along the axis a turn.
    pub tool: ToolSpec,
    /// The blank's size in Y, mm.
    pub across: f64,
    /// Its thickness, mm: about the same. Z 0 is on its top, so the axis is half of it under that.
    pub thick: f64,
    /// The axis's Y.
    pub center_y: f64,
    /// Where the stretch turned round starts, its lower X, mm: the tool's edge stays inside.
    pub from_x: f64,
    /// Where it ends, mm.
    pub to_x: f64,
    /// The diameter to leave, mm.
    pub diameter: f64,
}

/// Why a blank could not be turned round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoundingError {
    /// The tool itself.
    Tool(ToolError),
    /// The blank or the stretch is no size to cut.
    Blank,
    /// The diameter isn't above 0, or is more than the blank's side.
    Diameter,
    /// The stretch is shorter than the tool is wide.
    TooShort,
    /// It would take more than [`MAX_TURNS`].
    TooManyTurns,
}

impl std::fmt::Display for RoundingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RoundingError::Tool(e) => write!(f, "{e}"),
            RoundingError::Blank => f.write_str("the blank's size and the stretch to round must be above 0"),
            RoundingError::Diameter => f.write_str(
                "the finished diameter must be above 0 and at most the blank's side",
            ),
            RoundingError::TooShort => {
                f.write_str("the stretch to round must be longer than the tool is wide")
            }
            RoundingError::TooManyTurns => write!(
                f,
                "this takes more than {MAX_TURNS} turns: use a wider step-over, deeper passes or a shorter stretch"
            ),
        }
    }
}

impl std::error::Error for RoundingError {}

/// The work turning under the tool: what goes with a toolpath's passes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turning {
    /// The axis's Y and Z, mm.
    pub axis: Vec2,
    /// How far the work stands above Z 0 as it turns, mm.
    pub above: f64,
    /// For each pass, how far round the work is at the end of each move, degrees, from 0.
    pub degrees: Vec<Vec<f64>>,
    /// For each pass, the radius of the material it cuts into, mm.
    pub radius: Vec<f64>,
}

impl Turning {
    /// Moves the axis with the toolpath's points.
    pub(crate) fn shift(&mut self, by: Vec3) {
        self.axis = Vec2::new(self.axis.x + by.y, self.axis.y + by.z);
    }

    /// Those of the passes in `range`.
    pub(crate) fn passes_in(&self, range: std::ops::Range<usize>) -> Turning {
        Turning {
            axis: self.axis,
            above: self.above,
            degrees: self.degrees.get(range.clone()).unwrap_or_default().to_vec(),
            radius: self.radius.get(range).unwrap_or_default().to_vec(),
        }
    }

    /// How long move `k` of pass `i`, from `a` to `b`, takes in minutes: the tool at the first of
    /// `feeds` over the material's surface and down at no more than the second, and the axis no
    /// faster than `fastest` degrees a minute.
    pub fn minutes(
        &self,
        i: usize,
        k: usize,
        [a, b]: [Vec3; 2],
        [feed, plunge]: [f64; 2],
        fastest: Option<f64>,
    ) -> f64 {
        let degrees = self.degrees.get(i);
        let at = |k: usize| degrees.and_then(|d| d.get(k)).copied().unwrap_or(0.0);
        let turned = (at(k) - k.checked_sub(1).map_or(0.0, at)).abs();
        let round = turned.to_radians() * self.radius.get(i).copied().unwrap_or(0.0);
        let along = det::hypot(det::hypot(b.x - a.x, b.y - a.y), b.z - a.z);
        let limited = fastest.filter(|f| *f > 0.0).map_or(0.0, |f| turned / f);
        (det::hypot(round, along) / feed)
            .max(limited)
            .max((a.z - b.z) / plunge)
    }

    /// A point over the axis as it lies on the work when that has turned `degrees`.
    pub(crate) fn on_work(&self, p: Vec3, degrees: f64) -> Vec3 {
        let (s, c) = det::sin_cos(degrees.to_radians());
        let (y, z) = (p.y - self.axis.x, p.z - self.axis.y);
        Vec3::new(
            p.x,
            self.axis.x + y * c + z * s,
            self.axis.y - y * s + z * c,
        )
    }
}

impl RoundingSpec {
    /// Whether the blank can be turned round with these.
    pub fn validate(&self) -> Result<(), RoundingError> {
        self.tool
            .validate("rounding")
            .map_err(RoundingError::Tool)?;
        let sized = |v: f64| v > 0.0 && v <= MAX_BLANK;
        if !(sized(self.across)
            && sized(self.thick)
            && sized(self.to_x - self.from_x)
            && self.from_x.abs() <= MAX_BLANK
            && self.center_y.abs() <= MAX_BLANK)
        {
            return Err(RoundingError::Blank);
        }
        if !(self.diameter > 0.0 && self.diameter <= self.across.min(self.thick) + 1e-9) {
            return Err(RoundingError::Diameter);
        }
        if self.to_x - self.from_x < self.tool.diameter {
            return Err(RoundingError::TooShort);
        }
        if self.levels() * (self.turns_along() + 3.0) > MAX_TURNS {
            return Err(RoundingError::TooManyTurns);
        }
        Ok(())
    }

    /// The radius of the blank's corners.
    fn corners(&self) -> f64 {
        det::hypot(self.across, self.thick) / 2.0
    }

    fn levels(&self) -> f64 {
        ((self.corners() - self.diameter / 2.0) / self.tool.pass_depth).ceil()
    }

    /// The turns from one end to the other: whole, and no coarser than the step-over.
    fn turns_along(&self) -> f64 {
        let run = self.to_x - self.from_x - self.tool.diameter;
        (run / self.tool.stepover_width - 1e-9).ceil().max(0.0)
    }
}

/// Turns the blank round: a pass for each level, each a whole number of turns the same way. The tool
/// comes down to the level over one turn, goes round once in place, winds along to the other end
/// and goes round once more there; the next level winds back.
pub fn rounding(p: &RoundingSpec) -> Result<Toolpath, RoundingError> {
    p.validate()?;
    let (axis_z, inset) = (-p.thick / 2.0, p.tool.radius());
    let ends = [p.from_x + inset, p.to_x - inset];
    let turns = p.turns_along();
    let mut out = Toolpath::default();
    let mut turning = Turning {
        axis: Vec2::new(p.center_y, axis_z),
        above: p.corners() + axis_z,
        ..Turning::default()
    };
    let mut outer = p.corners();
    for (k, down) in pass_depths(outer - p.diameter / 2.0, p.tool.pass_depth)
        .into_iter()
        .enumerate()
    {
        let r = p.corners() - down;
        let (a, b) = if k % 2 == 0 {
            (ends[0], ends[1])
        } else {
            (ends[1], ends[0])
        };
        let to = |x: f64, r: f64, rapid: bool| Move {
            to: Vec3::new(x, p.center_y, axis_z + r),
            rapid,
        };
        let mut moves = vec![
            to(a, outer + APPROACH, true),
            to(a, r, false),
            to(a, r, false),
        ];
        moves.extend((1..=turns as usize).map(|t| to(a + (b - a) * t as f64 / turns, r, false)));
        if turns > 0.0 {
            moves.push(to(b, r, false));
        }
        turning
            .degrees
            .push((0..moves.len()).map(|t| 360.0 * t as f64).collect());
        turning.radius.push(outer);
        out.passes.push(Pass { moves });
        outer = r;
    }
    out.turning = Some(turning);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> RoundingSpec {
        RoundingSpec {
            tool: ToolSpec {
                diameter: 10.0,
                pass_depth: 5.0,
                stepover_width: 4.0,
                feed: 1000.0,
                ..ToolSpec::default()
            },
            across: 50.0,
            thick: 50.0,
            center_y: 25.0,
            from_x: 10.0,
            to_x: 110.0,
            diameter: 40.0,
        }
    }

    /// A 50 mm square stands 35.355 mm at its corners, so 15.355 mm come off in four levels of
    /// 3.839 mm; the 90 mm the tool runs take 23 turns of 3.913 mm.
    #[test]
    fn a_square_blank_is_turned_round_level_by_level() {
        let t = rounding(&spec()).unwrap();
        let turning = t.turning.as_ref().unwrap();
        assert_eq!(
            (t.passes.len(), turning.degrees.len(), turning.radius.len()),
            (4, 4, 4)
        );
        assert_eq!((turning.axis.x, turning.axis.y), (25.0, -25.0));
        assert!((turning.above - 10.355).abs() < 1e-3);
        let step = (50.0_f64 / 2.0_f64.sqrt() - 20.0) / 4.0;
        for (i, pass) in t.passes.iter().enumerate() {
            let r = 50.0 / 2.0_f64.sqrt() - step * (i + 1) as f64;
            assert!((turning.radius[i] - r - step).abs() < 1e-9);
            // In, once round, 23 along, once round.
            assert_eq!(pass.moves.len(), 27);
            assert_eq!(turning.degrees[i].len(), 27);
            assert_eq!(turning.degrees[i].last(), Some(&(26.0 * 360.0)));
            assert!(turning.degrees[i]
                .windows(2)
                .all(|w| (w[1] - w[0] - 360.0).abs() < 1e-9));
            // Down to the level from clear above what is there, and never under it.
            assert!(
                pass.moves[0].rapid
                    && (pass.moves[0].to.z + 25.0 - turning.radius[i] - 1.0).abs() < 1e-9
            );
            assert!(pass.moves[1..]
                .iter()
                .all(|m| !m.rapid && (m.to.z + 25.0 - r).abs() < 1e-9 && m.to.y == 25.0));
            let (first, last) = if i % 2 == 0 {
                (15.0, 105.0)
            } else {
                (105.0, 15.0)
            };
            let x: Vec<f64> = pass.moves.iter().map(|m| m.to.x).collect();
            assert_eq!((x[0], x[2], x[25], x[26]), (first, first, last, last));
            assert!(
                x.windows(2).all(|w| (w[1] - w[0]).abs() <= 4.0),
                "no coarser than the step-over"
            );
        }
        let floor = t.passes[3].moves[5].to.z;
        assert!(
            (floor + 5.0).abs() < 1e-9,
            "20 mm from the axis, 5 mm under the face"
        );
    }

    /// A blank a little off square still comes out at its diameter: the axis is half its thickness
    /// under the top, and the corners are where its two sizes put them.
    #[test]
    fn a_blank_off_square_is_turned_about_its_own_middle() {
        for (across, thick) in [(50.0, 49.6), (49.6, 50.0)] {
            let t = rounding(&RoundingSpec {
                across,
                thick,
                ..spec()
            })
            .unwrap();
            let turning = t.turning.as_ref().unwrap();
            assert!((turning.axis.y + thick / 2.0).abs() < 1e-12);
            let floor = t.passes.last().unwrap().moves.last().unwrap().to.z;
            assert!(
                (floor + thick / 2.0 - 20.0).abs() < 1e-9,
                "20 mm from the axis: {floor}"
            );
            assert!((turning.radius[0] - det::hypot(across, thick) / 2.0).abs() < 1e-12);
            assert!((turning.above - turning.radius[0] + thick / 2.0).abs() < 1e-12);
        }
        let too_big = RoundingSpec {
            thick: 49.6,
            diameter: 49.8,
            ..spec()
        };
        assert_eq!(rounding(&too_big).unwrap_err(), RoundingError::Diameter);
    }

    /// Once round at 1000 mm/min over the corners' 35.355 mm: 222.14 mm, 0.2221 minutes. With the
    /// axis at most 900 degrees a minute it takes 0.4.
    #[test]
    fn a_turns_time_is_the_feed_at_the_surface() {
        let t = rounding(&spec()).unwrap();
        let turning = t.turning.as_ref().unwrap();
        let ends = [t.passes[0].moves[1].to, t.passes[0].moves[2].to];
        let free = turning.minutes(0, 2, ends, [1000.0, 500.0], None);
        assert!((free - 0.22214).abs() < 1e-4, "{free}");
        assert!((turning.minutes(0, 2, ends, [1000.0, 500.0], Some(900.0)) - 0.4).abs() < 1e-12);
        // Down a 3.839 mm level at 5 mm a minute: 0.7678 minutes.
        let down = [
            t.passes[0].moves[0].to + Vec3::new(0.0, 0.0, -1.0),
            t.passes[0].moves[1].to,
        ];
        assert!((turning.minutes(0, 1, down, [1000.0, 5.0], None) - 0.7678).abs() < 1e-3);
        // Along as well as round: a little longer.
        let ends = [t.passes[0].moves[2].to, t.passes[0].moves[3].to];
        let along = det::hypot(222.144, 90.0 / 23.0) / 1000.0;
        assert!((turning.minutes(0, 3, ends, [1000.0, 500.0], None) - along).abs() < 1e-6);
    }

    /// The axis moves with the points, a piece keeps its own turns, and the picture winds round the
    /// work at each level's radius.
    #[test]
    fn the_turns_go_with_the_passes() {
        let mut t = rounding(&spec()).unwrap();
        let piece = t.passes_in(1..3);
        let (all, some) = (t.turning.clone().unwrap(), piece.turning.unwrap());
        assert_eq!(
            (&some.degrees[..], &some.radius[..]),
            (&all.degrees[1..3], &all.radius[1..3])
        );
        let last = t.passes_in(3..4);
        for s in crate::display_segments(&last, 0.0, 0) {
            if s.stroke == crate::Stroke::Cut {
                let r = det::hypot(s.b.y - 25.0, s.b.z + 25.0);
                assert!(r >= 20.0 - 1e-9 && r <= all.radius[3] + 1.0 + 1e-9, "{r}");
            }
        }
        t.shift(Vec3::new(1.0, 2.0, 3.0));
        let axis = t.turning.as_ref().unwrap().axis;
        assert_eq!((axis.x, axis.y), (27.0, -22.0));
        // A quarter turn brings the point over the axis to its side.
        let q = all.on_work(Vec3::new(0.0, 25.0, -5.0), 90.0);
        assert!(
            (q.y - 45.0).abs() < 1e-9 && (q.z + 25.0).abs() < 1e-9,
            "{q:?}"
        );
    }

    #[test]
    fn a_blank_that_cannot_be_rounded_is_refused() {
        let with = |f: &dyn Fn(&mut RoundingSpec)| {
            let mut p = spec();
            f(&mut p);
            rounding(&p).unwrap_err()
        };
        assert_eq!(with(&|p| p.diameter = 51.0), RoundingError::Diameter);
        assert_eq!(with(&|p| p.diameter = 0.0), RoundingError::Diameter);
        assert_eq!(with(&|p| p.across = f64::NAN), RoundingError::Blank);
        assert_eq!(with(&|p| p.to_x = 5.0), RoundingError::Blank);
        assert_eq!(with(&|p| p.to_x = 19.0), RoundingError::TooShort);
        assert_eq!(
            with(&|p| p.tool.stepover_width = 1e-4),
            RoundingError::TooManyTurns
        );
        assert!(matches!(
            with(&|p| p.tool.feed = 0.0),
            RoundingError::Tool(_)
        ));
        // The stretch no longer than the tool: round in place.
        let mut p = spec();
        p.to_x = 20.0;
        assert_eq!(rounding(&p).unwrap().passes[0].moves.len(), 3);
    }
}
