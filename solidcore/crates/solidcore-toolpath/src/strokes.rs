//! What the hand-made looks share: a seeded generator, so the same settings always give the same
//! strokes, and the dip a stroke cuts, in at the surface, to its depth at its middle, and out.

use cad_geom::det;

/// A small deterministic generator (splitmix64): the same seed gives the same numbers everywhere,
/// integer steps and one division.
pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn new(seed: u32) -> Random {
        Random(u64::from(seed) ^ 0x5DEE_CE66_D1CE_4E5B)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from 0 up to, not including, 1.
    pub(crate) fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The height of a stroke `depth` deep at `t`, 0 at its start and 1 at its end: 0 at both ends,
/// `-depth` at its middle.
pub(crate) fn dip(depth: f64, t: f64) -> f64 {
    -depth * det::sin(std::f64::consts::PI * t.clamp(0.0, 1.0)).max(0.0)
}

/// The fewest steps a whole stroke is cut in: an even number, so its middle, at its full depth, is
/// one of its points.
const LEAST_STEPS: f64 = 8.0;

/// The most steps one stroke is cut in.
const MOST_STEPS: f64 = 100_000.0;

/// Where the points are along the part from `from` to `to` of a stroke that starts at `start` and is
/// `length` long: `step` apart or closer, on a grid of an even number of steps over the whole
/// stroke, at least [`LEAST_STEPS`], so a short stroke still reaches its depth; `from` and `to` are
/// always among them.
pub(crate) fn stroke_points(start: f64, length: f64, [from, to]: [f64; 2], step: f64) -> Vec<f64> {
    let mut out = vec![from];
    if !(length > 0.0 && step > 0.0 && to > from) {
        return out;
    }
    let mut n = (length / step).ceil().clamp(LEAST_STEPS, MOST_STEPS);
    if n % 2.0 != 0.0 {
        n += 1.0;
    }
    let dx = length / n;
    let first = ((from - start) / dx).floor().max(0.0) + 1.0;
    let mut i = first;
    while i < n {
        let x = start + dx * i;
        if x >= to - 1e-9 {
            break;
        }
        if x > from + 1e-9 {
            out.push(x);
        }
        i += 1.0;
    }
    out.push(to);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_the_same_numbers_and_a_dip_its_depth() {
        let (mut a, mut b, mut c) = (Random::new(3), Random::new(3), Random::new(4));
        let (x, y, z) = (a.unit(), b.unit(), c.unit());
        assert!((x - y).abs() < f64::EPSILON && (x - z).abs() > f64::EPSILON);
        assert!((0.0..1.0).contains(&x));
        assert!(dip(2.0, 0.0).abs() < 1e-12 && dip(2.0, 1.0).abs() < 1e-12);
        assert!((dip(2.0, 0.5) + 2.0).abs() < 1e-12);
    }

    /// A short stroke is cut in eight steps, its middle among them; a long one a step apart; a part
    /// cut off at an edge keeps its ends and the grid's points between them.
    #[test]
    fn a_stroke_is_cut_in_enough_steps_to_reach_its_depth() {
        let short = stroke_points(0.0, 0.4, [0.0, 0.4], 1.0);
        assert_eq!(short.len(), 9, "{short:?}");
        assert!(short.iter().any(|x| (x - 0.2).abs() < 1e-12));
        assert!(short.iter().map(|&x| dip(1.0, x / 0.4)).fold(0.0, f64::min) < -0.999);
        let long = stroke_points(0.0, 20.0, [0.0, 20.0], 1.0);
        assert_eq!(long.len(), 21);
        let part = stroke_points(0.0, 20.0, [3.5, 9.25], 1.0);
        assert_eq!(part, [3.5, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 9.25]);
        assert_eq!(stroke_points(0.0, 1.0, [0.5, 0.5], 1.0), [0.5]);
    }
}
