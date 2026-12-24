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
}
