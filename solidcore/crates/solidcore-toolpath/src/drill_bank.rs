//! A drill bank: a head whose spindles stand in a line, evenly spaced, and always go down together.
//! It drills only where every spindle lands on a hole, so rows of holes at the head's spacing, as
//! for shelf pins, take a fraction of the plunges.

use cad_geom::vec_geom::Vec2Geom;
use cad_values::Vec2;

use super::drill::{drill, DrillError, DrillSpec};
use super::Toolpath;

/// The fewest and the most spindles a head may have.
pub const BANK_SPINDLES: std::ops::RangeInclusive<u32> = 2..=32;
/// The widest spacing between two spindles, mm.
pub const MAX_BANK_SPACING: f64 = 1_000.0;
/// How far a spindle may be from its hole's centre, mm.
const ON_HOLE: f64 = 0.05;

/// How far a hole's diameter may be from the drills', mm: another size is another drill's hole.
const SAME_SIZE: f64 = 0.25;

/// Which way the other spindles stand from the first, as the machine sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BankDir {
    /// Towards higher X.
    #[default]
    XPlus,
    /// Towards lower X.
    XMinus,
    /// Towards higher Y.
    YPlus,
    /// Towards lower Y.
    YMinus,
}

impl BankDir {
    /// The direction, one long.
    fn unit(self) -> Vec2 {
        match self {
            BankDir::XPlus => Vec2::new(1.0, 0.0),
            BankDir::XMinus => Vec2::new(-1.0, 0.0),
            BankDir::YPlus => Vec2::new(0.0, 1.0),
            BankDir::YMinus => Vec2::new(0.0, -1.0),
        }
    }
}

/// The drill bank's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillBankSpec {
    /// How each spindle drills. Its diameter limits aren't read: a hole is drilled when it is the
    /// drills' size.
    pub drill: DrillSpec,
    /// How many spindles the head has.
    pub spindles: u32,
    /// From one spindle to the next, mm.
    pub spacing: f64,
    /// Which way the others stand from the first.
    pub direction: BankDir,
}

/// Why a drill bank could not drill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrillBankError {
    /// The drilling itself.
    Drill(DrillError),
    /// The number of spindles is outside [`BANK_SPINDLES`].
    Spindles,
    /// The spacing isn't above the drill's diameter, or is above [`MAX_BANK_SPACING`].
    Spacing,
    /// No row of holes fits the head.
    NoRow,
}

impl std::fmt::Display for DrillBankError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DrillBankError::Drill(e) => write!(f, "{e}"),
            DrillBankError::Spindles => write!(
                f,
                "a drill bank has {} to {} spindles",
                BANK_SPINDLES.start(),
                BANK_SPINDLES.end()
            ),
            DrillBankError::Spacing => write!(
                f,
                "the spindles' spacing must be more than the drill's diameter and at most {MAX_BANK_SPACING} mm"
            ),
            DrillBankError::NoRow => f.write_str(
                "no row of the picked holes fits the head: every spindle goes down each time, so a row needs a hole of the drills' size for each one, at the head's spacing",
            ),
        }
    }
}

impl std::error::Error for DrillBankError {}

impl DrillBankSpec {
    /// Whether the head and the drilling can be used.
    pub fn validate(&self) -> Result<(), DrillBankError> {
        self.drill.validate().map_err(DrillBankError::Drill)?;
        if !BANK_SPINDLES.contains(&self.spindles) {
            return Err(DrillBankError::Spindles);
        }
        if !(self.spacing > self.drill.tool.diameter && self.spacing <= MAX_BANK_SPACING) {
            return Err(DrillBankError::Spacing);
        }
        Ok(())
    }

    /// From one spindle to the next.
    fn step(&self) -> Vec2 {
        self.direction.unit() * self.spacing
    }
}

/// Where the head goes down.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BankPlan {
    /// The first spindle's place at each plunge.
    pub at: Vec<Vec2>,
    /// How many holes no plunge reaches.
    pub left_out: usize,
}

/// The plunges that drill `holes` with the head of `p`, each spindle on a hole at every one. Holes
/// in one place count as one.
pub fn bank_plan(holes: &[Vec2], p: &DrillBankSpec) -> BankPlan {
    let step = p.step();
    let n = p.spindles as usize;
    let unit = p.direction.unit();
    let along = |q: &Vec2| q.x * unit.x + q.y * unit.y;
    let mut holes: Vec<Vec2> = holes.to_vec();
    holes.sort_by(|a, b| along(a).total_cmp(&along(b)));
    // The hole at a place, and the ones within reach of it in the sorted list.
    let find = |list: &[Vec2], q: Vec2| {
        let from = list.partition_point(|h| along(h) < along(&q) - ON_HOLE);
        let near = list.iter().enumerate().skip(from);
        near.take_while(|(_, h)| along(h) <= along(&q) + ON_HOLE)
            .find(|(_, h)| h.dist(q) <= ON_HOLE)
            .map(|(i, _)| i)
    };
    let mut single: Vec<Vec2> = Vec::with_capacity(holes.len());
    for h in holes {
        if find(&single, h).is_none() {
            single.push(h);
        }
    }
    let mut taken = vec![false; single.len()];
    let mut plan = BankPlan::default();
    for i in 0..single.len() {
        // The run this hole starts: sorted along the head, so none before it is still free.
        let mut run: Vec<Vec2> = Vec::new();
        let mut next = Some(i);
        while let Some(k) = next {
            let (Some(h), Some(t)) = (single.get(k), taken.get_mut(k)) else {
                break;
            };
            if *t {
                break;
            }
            *t = true;
            run.push(*h);
            next = find(&single, *h + step);
        }
        cover(&run, n, step, &mut plan);
    }
    plan
}

/// Adds the plunges for one run of holes to `plan`: at each hole not drilled yet the head goes on
/// from there, or as far back as it must to have a hole under every spindle.
fn cover(run: &[Vec2], n: usize, step: Vec2, plan: &mut BankPlan) {
    let mut i = 0;
    while i < run.len() {
        let first = (i + 1).saturating_sub(n);
        let from = (first..=i).rev().find_map(|from| {
            let holes = run.get(from..from + n)?;
            Some((from, on_all(holes, step)?))
        });
        if let Some((from, at)) = from {
            plan.at.push(at);
            i = from + n;
        } else {
            plan.left_out += 1;
            i += 1;
        }
    }
}

/// The first spindle's place that puts each spindle on its hole, shared evenly between them; none
/// when one of them would miss.
fn on_all(holes: &[Vec2], step: Vec2) -> Option<Vec2> {
    let firsts: Vec<Vec2> = holes
        .iter()
        .enumerate()
        .map(|(k, h)| *h - step * k as f64)
        .collect();
    let sum = firsts.iter().fold(Vec2::ZERO, |s, q| s + *q);
    let at = sum * (1.0 / firsts.len().max(1) as f64);
    firsts.iter().all(|q| q.dist(at) <= ON_HOLE).then_some(at)
}

/// Drills the holes of `circles` that the head of `p` can reach, each plunge as Drilling makes one.
/// The moves are the first spindle's; the others are in [`Toolpath::also_at`].
pub fn drill_bank(circles: &[(Vec2, f64)], p: &DrillBankSpec) -> Result<Toolpath, DrillBankError> {
    p.validate()?;
    if circles.is_empty() {
        return Err(DrillBankError::Drill(DrillError::NoCircles));
    }
    let size = p.drill.tool.diameter;
    let sized = |r: f64| (r * 2.0 - size).abs() <= SAME_SIZE;
    let holes: Vec<Vec2> = circles
        .iter()
        .filter(|(_, r)| sized(*r))
        .map(|(c, _)| *c)
        .collect();
    let other = circles.len() - holes.len();
    let plan = bank_plan(&holes, p);
    if plan.at.is_empty() {
        return Err(DrillBankError::NoRow);
    }
    let each = DrillSpec {
        min_diameter: 0.0,
        max_diameter: 0.0,
        ..p.drill.clone()
    };
    let places: Vec<(Vec2, f64)> = plan.at.iter().map(|q| (*q, 0.0)).collect();
    let mut out = drill(&places, &each).map_err(DrillBankError::Drill)?;
    out.also_at = (1..p.spindles).map(|k| p.step() * f64::from(k)).collect();
    if plan.left_out > 0 {
        out.warnings.push(format!(
            "{} of the {} picked holes are not in a row that fits the head and are left out: drill them with Drilling",
            plan.left_out,
            circles.len()
        ));
    }
    if other > 0 {
        out.warnings.push(format!(
            "{other} of the {} picked holes are not the drills' {size} mm and are left out",
            circles.len()
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(spindles: u32) -> DrillBankSpec {
        DrillBankSpec {
            drill: DrillSpec::default(),
            spindles,
            spacing: 32.0,
            direction: BankDir::XPlus,
        }
    }

    /// `n` holes 32 mm apart from (x, y).
    fn row(n: usize, x: f64, y: f64) -> Vec<Vec2> {
        (0..n).map(|k| Vec2::new(x + 32.0 * k as f64, y)).collect()
    }

    /// Every spindle of every plunge is on a hole, and the holes none is on are those left out.
    fn check(holes: &[Vec2], p: &DrillBankSpec) -> BankPlan {
        let plan = bank_plan(holes, p);
        let spindles: Vec<Vec2> = plan
            .at
            .iter()
            .flat_map(|q| (0..p.spindles).map(|k| *q + p.step() * f64::from(k)))
            .collect();
        for s in &spindles {
            assert!(holes.iter().any(|h| h.dist(*s) <= ON_HOLE), "{s:?}");
        }
        let missed = holes
            .iter()
            .filter(|h| !spindles.iter().any(|s| s.dist(**h) <= ON_HOLE))
            .count();
        assert_eq!(missed, plan.left_out);
        plan
    }

    #[test]
    fn a_row_takes_its_length_over_the_head() {
        for (holes, plunges, left_out) in [(10, 2, 0), (12, 3, 0), (5, 1, 0), (4, 0, 4), (6, 2, 0)]
        {
            let plan = check(&row(holes, 7.0, 9.0), &spec(5));
            assert_eq!(
                (plan.at.len(), plan.left_out),
                (plunges, left_out),
                "{holes}"
            );
        }
        // The last goes back into holes already drilled, to end on the last one.
        let plan = check(&row(12, 0.0, 0.0), &spec(5));
        let x: Vec<f64> = plan.at.iter().map(|q| q.x).collect();
        assert_eq!(x, [0.0, 160.0, 224.0]);
    }

    /// Two rows, one with holes between the others at half the spacing, a gap in a row, and a hole
    /// drawn twice.
    #[test]
    fn rows_are_found_among_other_holes() {
        let mut holes = row(6, 0.0, 0.0);
        holes.extend(row(6, 16.0, 0.0));
        holes.extend(row(3, 0.0, 50.0));
        // The gap leaves 3 and 2.
        holes.extend(row(2, 128.0, 50.0));
        holes.reverse();
        let plan = check(&holes, &spec(3));
        assert_eq!((plan.at.len(), plan.left_out), (5, 2));
        holes.push(Vec2::new(0.0, 0.01));
        assert_eq!(bank_plan(&holes, &spec(3)).left_out, 2);
        // The same, up the sheet.
        let up: Vec<Vec2> = holes.iter().map(|h| Vec2::new(h.y, h.x)).collect();
        let along_y = DrillBankSpec {
            direction: BankDir::YPlus,
            ..spec(3)
        };
        assert_eq!(check(&up, &along_y).at.len(), 5);
        assert!(bank_plan(&up, &spec(3)).at.is_empty());
        // The first spindle at the other end: the same holes, from their far ends.
        let back = DrillBankSpec {
            direction: BankDir::XMinus,
            ..spec(3)
        };
        let plan = check(&row(3, 5.0, 1.0), &back);
        assert_eq!(plan.at, [Vec2::new(69.0, 1.0)]);
    }

    /// Each hole 0.04 mm wide of its place is near its neighbour, but not the last of five.
    #[test]
    fn small_errors_that_add_up_do_not_miss_a_hole() {
        let holes: Vec<Vec2> = (0..5)
            .map(|k| Vec2::new(32.04 * f64::from(k), 0.0))
            .collect();
        assert_eq!(check(&holes, &spec(5)).left_out, 5);
        assert_eq!(check(&holes[..3], &spec(3)).at.len(), 1);
    }

    #[test]
    fn each_plunge_is_a_drilled_hole_and_says_where_the_others_are() {
        let circles: Vec<(Vec2, f64)> = row(7, 0.0, 0.0).into_iter().map(|c| (c, 1.5)).collect();
        let mut with = circles.clone();
        with.push((Vec2::new(500.0, 0.0), 1.5));
        // Another size, though it would lengthen the row.
        with.push((Vec2::new(224.0, 0.0), 2.5));
        let p = spec(5);
        let t = drill_bank(&with, &p).unwrap();
        let alone = drill(&[(Vec2::ZERO, 1.5), (Vec2::new(64.0, 0.0), 1.5)], &p.drill).unwrap();
        assert_eq!(t.passes, alone.passes);
        let x: Vec<f64> = t.also_at.iter().map(|q| q.x).collect();
        assert_eq!(x, [32.0, 64.0, 96.0, 128.0]);
        assert!(
            t.warnings[0].starts_with("1 of the 9 picked holes"),
            "{:?}",
            t.warnings
        );
        assert!(
            t.warnings[1].contains("not the drills' 3 mm"),
            "{:?}",
            t.warnings
        );
    }

    #[test]
    fn a_head_that_cannot_drill_is_refused() {
        let circles: Vec<(Vec2, f64)> = row(4, 0.0, 0.0).into_iter().map(|c| (c, 1.5)).collect();
        let with = |f: &dyn Fn(&mut DrillBankSpec)| {
            let mut p = spec(4);
            f(&mut p);
            drill_bank(&circles, &p).unwrap_err()
        };
        assert_eq!(with(&|p| p.spindles = 1), DrillBankError::Spindles);
        assert_eq!(with(&|p| p.spindles = 33), DrillBankError::Spindles);
        assert_eq!(with(&|p| p.spindles = 5), DrillBankError::NoRow);
        assert_eq!(with(&|p| p.spacing = 3.0), DrillBankError::Spacing);
        assert_eq!(with(&|p| p.spacing = f64::NAN), DrillBankError::Spacing);
        assert_eq!(
            with(&|p| p.drill.depth = 0.0),
            DrillBankError::Drill(DrillError::DepthPeckDwellInvalid)
        );
        assert_eq!(
            with(&|p| p.drill.tool.diameter = 9.0),
            DrillBankError::NoRow
        );
    }
}
