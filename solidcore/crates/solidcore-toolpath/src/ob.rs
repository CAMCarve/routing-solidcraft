#![cfg(test)]
//! The OB lettering fixture: Carvepath's `crates/engine/tests/data/ob_sketch.json`
//! (the lettering "Ob"), ported to `Seg2`s. Every curve is a conic of shape ratio
//! 0.5 — an ordinary quadratic Bézier, weight 1 — or a line, so the ported fixture
//! flattens through the same formulae as upstream's and the oracle's numbers carry
//! over. Generated from the JSON; the profiles are the sketch's, in its order.

use cad_values::{Seg2, Vec2};

use super::region::{inked_regions, SketchProfile};
use super::Region;

/// The four profiles of the OB sketch, in the sketch's order: the O (outer, with its
/// counter as a hole), the O's counter on its own, the b (outer, with its counter),
/// and the b's counter on its own.
pub(crate) fn ob_profiles() -> Vec<SketchProfile> {
    vec![
        SketchProfile {
            outer: vec![
                Seg2::Conic {
                    a: Vec2::new(21.220724, 10.092264),
                    apex: Vec2::new(21.220724, 6.955287),
                    b: Vec2::new(20.021292, 4.599006),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(20.035486, 15.557133),
                    apex: Vec2::new(21.220724, 13.243435),
                    b: Vec2::new(21.220724, 10.092264),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(16.607523, 19.084457),
                    apex: Vec2::new(18.850248, 17.87083),
                    b: Vec2::new(20.035486, 15.557133),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(11.312988, 20.298084),
                    apex: Vec2::new(14.364798, 20.298084),
                    b: Vec2::new(16.607523, 19.084457),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(4.002839, 17.594038),
                    apex: Vec2::new(6.628815, 20.298084),
                    b: Vec2::new(11.312988, 20.298084),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(1.376863, 10.092264),
                    apex: Vec2::new(1.376863, 14.889993),
                    b: Vec2::new(4.002839, 17.594038),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(2.555004, 4.577715),
                    apex: Vec2::new(1.376863, 6.941093),
                    b: Vec2::new(1.376863, 10.092264),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(5.968772, 0.965224),
                    apex: Vec2::new(3.733144, 2.214336),
                    b: Vec2::new(2.555004, 4.577715),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(11.284599, -0.283889),
                    apex: Vec2::new(8.2044, -0.283889),
                    b: Vec2::new(5.968772, 0.965224),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(16.579134, 0.979418),
                    apex: Vec2::new(14.336409, -0.283889),
                    b: Vec2::new(11.284599, -0.283889),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(20.021292, 4.599006),
                    apex: Vec2::new(18.821859, 2.242725),
                    b: Vec2::new(16.579134, 0.979418),
                    w: 1.0,
                },
            ],
            holes: vec![vec![
                Seg2::Conic {
                    a: Vec2::new(18.452803, 10.092264),
                    apex: Vec2::new(18.452803, 13.825408),
                    b: Vec2::new(16.586231, 15.954578),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(16.586231, 15.954578),
                    apex: Vec2::new(14.719659, 18.083747),
                    b: Vec2::new(11.312988, 18.083747),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(11.312988, 18.083747),
                    apex: Vec2::new(7.877928, 18.083747),
                    b: Vec2::new(6.004258, 15.982967),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(6.004258, 15.982967),
                    apex: Vec2::new(4.130589, 13.882186),
                    b: Vec2::new(4.130589, 10.092264),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(4.130589, 10.092264),
                    apex: Vec2::new(4.130589, 6.330731),
                    b: Vec2::new(6.02555, 4.123492),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(6.02555, 4.123492),
                    apex: Vec2::new(7.920511, 1.916253),
                    b: Vec2::new(11.284599, 1.916253),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(11.284599, 1.916253),
                    apex: Vec2::new(14.748048, 1.916253),
                    b: Vec2::new(16.600426, 4.05252),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(16.600426, 4.05252),
                    apex: Vec2::new(18.452803, 6.188786),
                    b: Vec2::new(18.452803, 10.092264),
                    w: 1.0,
                },
            ]],
        },
        SketchProfile {
            outer: vec![
                Seg2::Conic {
                    a: Vec2::new(18.452803, 10.092264),
                    apex: Vec2::new(18.452803, 13.825408),
                    b: Vec2::new(16.586231, 15.954578),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(16.586231, 15.954578),
                    apex: Vec2::new(14.719659, 18.083747),
                    b: Vec2::new(11.312988, 18.083747),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(11.312988, 18.083747),
                    apex: Vec2::new(7.877928, 18.083747),
                    b: Vec2::new(6.004258, 15.982967),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(6.004258, 15.982967),
                    apex: Vec2::new(4.130589, 13.882186),
                    b: Vec2::new(4.130589, 10.092264),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(4.130589, 10.092264),
                    apex: Vec2::new(4.130589, 6.330731),
                    b: Vec2::new(6.02555, 4.123492),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(6.02555, 4.123492),
                    apex: Vec2::new(7.920511, 1.916253),
                    b: Vec2::new(11.284599, 1.916253),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(11.284599, 1.916253),
                    apex: Vec2::new(14.748048, 1.916253),
                    b: Vec2::new(16.600426, 4.05252),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(16.600426, 4.05252),
                    apex: Vec2::new(18.452803, 6.188786),
                    b: Vec2::new(18.452803, 10.092264),
                    w: 1.0,
                },
            ],
            holes: vec![],
        },
        SketchProfile {
            outer: vec![
                Seg2::Conic {
                    a: Vec2::new(37.558552, 7.750177),
                    apex: Vec2::new(37.558552, -0.283889),
                    b: Vec2::new(31.909155, -0.283889),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(36.188786, 13.683463),
                    apex: Vec2::new(37.558552, 11.724627),
                    b: Vec2::new(37.558552, 7.750177),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(31.909155, 15.6423),
                    apex: Vec2::new(34.819021, 15.6423),
                    b: Vec2::new(36.188786, 13.683463),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(29.006388, 15.003549),
                    apex: Vec2::new(30.177431, 15.6423),
                    b: Vec2::new(31.909155, 15.6423),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(27.125621, 12.888573),
                    apex: Vec2::new(27.835344, 14.364798),
                    b: Vec2::new(29.006388, 15.003549),
                    w: 1.0,
                },
                Seg2::Line {
                    a: Vec2::new(27.068843, 12.888573),
                    b: Vec2::new(27.125621, 12.888573),
                },
                Seg2::Conic {
                    a: Vec2::new(27.125621, 15.060326),
                    apex: Vec2::new(27.125621, 14.137686),
                    b: Vec2::new(27.068843, 12.888573),
                    w: 1.0,
                },
                Seg2::Line {
                    a: Vec2::new(27.125621, 21.064585),
                    b: Vec2::new(27.125621, 15.060326),
                },
                Seg2::Line {
                    a: Vec2::new(24.570617, 21.064585),
                    b: Vec2::new(27.125621, 21.064585),
                },
                Seg2::Line {
                    a: Vec2::new(24.570617, 3.165366),
                    b: Vec2::new(24.570617, 21.064585),
                },
                Seg2::Conic {
                    a: Vec2::new(24.485451, 0.0),
                    apex: Vec2::new(24.570617, 0.766501),
                    b: Vec2::new(24.570617, 3.165366),
                    w: 1.0,
                },
                Seg2::Line {
                    a: Vec2::new(26.955287, 0.0),
                    b: Vec2::new(24.485451, 0.0),
                },
                Seg2::Conic {
                    a: Vec2::new(27.040454, 1.043293),
                    apex: Vec2::new(26.983676, 0.141945),
                    b: Vec2::new(26.955287, 0.0),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(27.097232, 2.38467),
                    apex: Vec2::new(27.097232, 1.944642),
                    b: Vec2::new(27.040454, 1.043293),
                    w: 1.0,
                },
                Seg2::Line {
                    a: Vec2::new(27.125621, 2.38467),
                    b: Vec2::new(27.097232, 2.38467),
                },
                Seg2::Conic {
                    a: Vec2::new(29.006388, 0.347764),
                    apex: Vec2::new(27.849539, 0.979418),
                    b: Vec2::new(27.125621, 2.38467),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(31.909155, -0.283889),
                    apex: Vec2::new(30.163236, -0.283889),
                    b: Vec2::new(29.006388, 0.347764),
                    w: 1.0,
                },
            ],
            holes: vec![vec![
                Seg2::Conic {
                    a: Vec2::new(34.875798, 7.665011),
                    apex: Vec2::new(34.875798, 10.887154),
                    b: Vec2::new(34.024131, 12.278211),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(34.024131, 12.278211),
                    apex: Vec2::new(33.172463, 13.669269),
                    b: Vec2::new(31.25621, 13.669269),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(31.25621, 13.669269),
                    apex: Vec2::new(29.098652, 13.669269),
                    b: Vec2::new(28.112136, 12.193045),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(28.112136, 12.193045),
                    apex: Vec2::new(27.125621, 10.71682),
                    b: Vec2::new(27.125621, 7.508872),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(27.125621, 7.508872),
                    apex: Vec2::new(27.125621, 4.485451),
                    b: Vec2::new(28.090845, 3.044713),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(28.090845, 3.044713),
                    apex: Vec2::new(29.056068, 1.603974),
                    b: Vec2::new(31.227821, 1.603974),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(31.227821, 1.603974),
                    apex: Vec2::new(33.158268, 1.603974),
                    b: Vec2::new(34.017033, 3.030518),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(34.017033, 3.030518),
                    apex: Vec2::new(34.875798, 4.457062),
                    b: Vec2::new(34.875798, 7.665011),
                    w: 1.0,
                },
            ]],
        },
        SketchProfile {
            outer: vec![
                Seg2::Conic {
                    a: Vec2::new(34.875798, 7.665011),
                    apex: Vec2::new(34.875798, 10.887154),
                    b: Vec2::new(34.024131, 12.278211),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(34.024131, 12.278211),
                    apex: Vec2::new(33.172463, 13.669269),
                    b: Vec2::new(31.25621, 13.669269),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(31.25621, 13.669269),
                    apex: Vec2::new(29.098652, 13.669269),
                    b: Vec2::new(28.112136, 12.193045),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(28.112136, 12.193045),
                    apex: Vec2::new(27.125621, 10.71682),
                    b: Vec2::new(27.125621, 7.508872),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(27.125621, 7.508872),
                    apex: Vec2::new(27.125621, 4.485451),
                    b: Vec2::new(28.090845, 3.044713),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(28.090845, 3.044713),
                    apex: Vec2::new(29.056068, 1.603974),
                    b: Vec2::new(31.227821, 1.603974),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(31.227821, 1.603974),
                    apex: Vec2::new(33.158268, 1.603974),
                    b: Vec2::new(34.017033, 3.030518),
                    w: 1.0,
                },
                Seg2::Conic {
                    a: Vec2::new(34.017033, 3.030518),
                    apex: Vec2::new(34.875798, 4.457062),
                    b: Vec2::new(34.875798, 7.665011),
                    w: 1.0,
                },
            ],
            holes: vec![],
        },
    ]
}

/// The OB sketch's inked regions at the default step: the O and the b, the two
/// counters skipped.
pub(crate) fn ob_regions() -> Vec<Region> {
    inked_regions(&ob_profiles(), 0.15).unwrap().0
}
