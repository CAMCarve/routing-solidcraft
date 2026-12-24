//! A toolpath as lines to draw: each move a segment classed as a cut, a plunge or a rapid, with
//! runs of cuts thinned for display — never for cutting: the export writes every point.

use cad_values::Vec3;

use super::toolpath::Toolpath;

/// What a drawn segment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    /// The tool moving through the material at its feed.
    Cut,
    /// The tool feeding straight down.
    Plunge,
    /// A rapid: the tool moving clear of the material.
    Rapid,
}

/// One segment to draw, from `a` to `b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    /// Where the segment starts, mm.
    pub a: Vec3,
    /// Where it ends, mm.
    pub b: Vec3,
    /// What it is.
    pub stroke: Stroke,
}

/// How far a move may run sideways and still count as a plunge, mm.
const STRAIGHT_DOWN: f64 = 1e-6;

/// `t`'s moves as segments to draw. Each pass starts with a plunge from the material's top
/// (Z 0) to its first point when that point is below it, as the writer feeds down from the
/// clearance there; the travel between passes is not drawn. A cut point within `tolerance` of the
/// line from the last point kept to the next one is dropped, so a dense run shows as the shape it
/// makes; and past `most` segments, runs of cuts keep every k-th point so the drawing stays
/// within about `most`. A tolerance or limit that is not a positive number thins nothing.
pub fn display_segments(t: &Toolpath, tolerance: f64, most: usize) -> Vec<Segment> {
    let thin = tolerance.is_finite() && tolerance > 0.0;
    let wound;
    let t = match &t.turning {
        Some(turning) => {
            wound = round_the_work(t, turning);
            &wound
        }
        None => t,
    };
    let mut out = segments(t, if thin { tolerance } else { 0.0 });
    // Every spindle of a head, where it goes.
    let first = out.len();
    for by in &t.also_at {
        let by = Vec3::new(by.x, by.y, 0.0);
        let there = |s: &Segment| Segment {
            a: s.a + by,
            b: s.b + by,
            stroke: s.stroke,
        };
        let more: Vec<Segment> = out.iter().take(first).map(there).collect();
        out.extend(more);
    }
    if most > 0 && out.len() > most {
        let cuts = out.iter().filter(|s| s.stroke == Stroke::Cut).count();
        let others = out.len() - cuts;
        let room = most.saturating_sub(others).max(1);
        let stride = cuts.div_ceil(room).max(1);
        out = strided(&out, stride);
    }
    out
}

/// The degrees between two points of a drawn turn.
const DRAWN_STEP: f64 = 10.0;

/// The path as the turning work carries it: each move wound round the axis.
fn round_the_work(t: &Toolpath, turning: &crate::Turning) -> Toolpath {
    let wind = |(pass, degrees): (&crate::Pass, &Vec<f64>)| {
        let mut moves: Vec<crate::Move> = Vec::new();
        let mut before: Option<(Vec3, f64)> = None;
        for (m, &d) in pass.moves.iter().zip(degrees) {
            let (from, was) = before.unwrap_or((m.to, d));
            let n = ((d - was).abs() / DRAWN_STEP).ceil().max(1.0) as usize;
            moves.extend((1..=n).map(|k| {
                let f = k as f64 / n as f64;
                crate::Move {
                    to: turning.on_work(from + (m.to - from) * f, was + (d - was) * f),
                    rapid: m.rapid,
                }
            }));
            before = Some((m.to, d));
        }
        crate::Pass { moves }
    };
    Toolpath {
        passes: t.passes.iter().zip(&turning.degrees).map(wind).collect(),
        ..Toolpath::default()
    }
}

/// Every move as a segment, cut points within `tolerance` of their neighbours' line dropped.
fn segments(t: &Toolpath, tolerance: f64) -> Vec<Segment> {
    let mut out = Vec::new();
    for pass in &t.passes {
        let Some((first, moves)) = pass.moves.split_first() else {
            continue;
        };
        if first.to.z < 0.0 && !first.rapid {
            out.push(Segment {
                a: Vec3::new(first.to.x, first.to.y, 0.0),
                b: first.to,
                stroke: Stroke::Plunge,
            });
        }
        let mut at = first.to;
        for (i, m) in moves.iter().enumerate() {
            let stroke = stroke_of(at, m.to, m.rapid);
            if stroke == Stroke::Cut && tolerance > 0.0 {
                let next = moves
                    .get(i + 1)
                    .filter(|n| stroke_of(m.to, n.to, n.rapid) == Stroke::Cut);
                if next.is_some_and(|n| off_line(m.to, at, n.to) <= tolerance) {
                    continue;
                }
            }
            out.push(Segment {
                a: at,
                b: m.to,
                stroke,
            });
            at = m.to;
        }
    }
    out
}

/// What the move from `a` to `b` is.
fn stroke_of(a: Vec3, b: Vec3, rapid: bool) -> Stroke {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    if rapid {
        Stroke::Rapid
    } else if dx * dx + dy * dy <= STRAIGHT_DOWN * STRAIGHT_DOWN && b.z < a.z {
        Stroke::Plunge
    } else {
        Stroke::Cut
    }
}

/// How far `p` lies from the segment `a`–`b`.
fn off_line(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let dot = |u: Vec3, v: Vec3| u.x * v.x + u.y * v.y + u.z * v.z;
    let ab = b - a;
    let len2 = dot(ab, ab);
    let t = if len2 > 0.0 {
        (dot(p - a, ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = p - (a + ab * t);
    dot(d, d).sqrt()
}

/// `segs` with each run of cuts joined k at a time: every k-th point kept, a run's last always.
fn strided(segs: &[Segment], k: usize) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut run: Option<(Vec3, Vec3, usize)> = None;
    for s in segs {
        if s.stroke == Stroke::Cut {
            let (start, _, n) = match run {
                Some((start, end, n)) if end == s.a => (start, end, n),
                _ => {
                    if let Some((a, b, _)) = run.take() {
                        out.push(Segment {
                            a,
                            b,
                            stroke: Stroke::Cut,
                        });
                    }
                    (s.a, s.a, 0)
                }
            };
            if n + 1 >= k {
                out.push(Segment {
                    a: start,
                    b: s.b,
                    stroke: Stroke::Cut,
                });
                run = Some((s.b, s.b, 0));
            } else {
                run = Some((start, s.b, n + 1));
            }
        } else {
            if let Some((a, b, n)) = run.take() {
                if n > 0 {
                    out.push(Segment {
                        a,
                        b,
                        stroke: Stroke::Cut,
                    });
                }
            }
            out.push(*s);
        }
    }
    if let Some((a, b, n)) = run {
        if n > 0 {
            out.push(Segment {
                a,
                b,
                stroke: Stroke::Cut,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolpath::{Move, Pass};

    fn cut(x: f64, y: f64, z: f64) -> Move {
        Move {
            to: Vec3::new(x, y, z),
            rapid: false,
        }
    }

    /// A pass 3 mm down round a 10 mm square, then a rapid up.
    fn square() -> Toolpath {
        let moves = vec![
            cut(0.0, 0.0, -3.0),
            cut(10.0, 0.0, -3.0),
            cut(10.0, 10.0, -3.0),
            cut(0.0, 10.0, -3.0),
            cut(0.0, 0.0, -3.0),
            Move {
                to: Vec3::new(0.0, 0.0, 5.0),
                rapid: true,
            },
        ];
        Toolpath {
            passes: vec![Pass { moves }],
            ..Toolpath::default()
        }
    }

    /// The square: a plunge from the top to its first point, four cuts, and the rapid out.
    #[test]
    fn each_move_is_a_segment_of_its_kind() {
        let s = display_segments(&square(), 0.0, 0);
        let kinds: Vec<Stroke> = s.iter().map(|x| x.stroke).collect();
        assert_eq!(
            kinds,
            [
                Stroke::Plunge,
                Stroke::Cut,
                Stroke::Cut,
                Stroke::Cut,
                Stroke::Cut,
                Stroke::Rapid
            ]
        );
        assert_eq!(
            (s[0].a, s[0].b),
            (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -3.0))
        );
        assert_eq!(s[2].b, Vec3::new(10.0, 10.0, -3.0));
    }

    /// A straight cut sampled every 0.1 mm draws as one segment; a corner is kept.
    #[test]
    fn points_on_a_straight_run_are_dropped_and_corners_kept() {
        let mut moves: Vec<Move> = (0..=100)
            .map(|i| cut(f64::from(i) * 0.1, 0.0, -1.0))
            .collect();
        moves.push(cut(10.0, 5.0, -1.0));
        let t = Toolpath {
            passes: vec![Pass { moves }],
            ..Toolpath::default()
        };
        let s = display_segments(&t, 0.01, 0);
        let cuts: Vec<&Segment> = s.iter().filter(|x| x.stroke == Stroke::Cut).collect();
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        assert_eq!(cuts[0].b, Vec3::new(10.0, 0.0, -1.0));
        assert_eq!(cuts[1].b, Vec3::new(10.0, 5.0, -1.0));
    }

    /// Past the limit, a run of cuts keeps every k-th point: 1,000 zig-zag cuts within 100
    /// segments, still from the run's first point to its last.
    #[test]
    fn a_dense_path_stays_within_the_limit() {
        let moves: Vec<Move> = (0..=1000)
            .map(|i| cut(f64::from(i), if i % 2 == 0 { 0.0 } else { 1.0 }, -1.0))
            .collect();
        let t = Toolpath {
            passes: vec![Pass { moves }],
            ..Toolpath::default()
        };
        let s = display_segments(&t, 0.0, 100);
        assert!(s.len() <= 101, "{}", s.len());
        let cuts: Vec<&Segment> = s.iter().filter(|x| x.stroke == Stroke::Cut).collect();
        assert_eq!(cuts.first().map(|c| c.a), Some(Vec3::new(0.0, 0.0, -1.0)));
        assert_eq!(cuts.last().map(|c| c.b), Some(Vec3::new(1000.0, 0.0, -1.0)));
        assert!(
            cuts.windows(2).all(|w| w[0].b == w[1].a),
            "the run stays joined"
        );
    }

    /// Hostile limits thin nothing and never panic.
    #[test]
    fn odd_limits_thin_nothing() {
        for tol in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(display_segments(&square(), tol, 0).len(), 6);
        }
        assert_eq!(display_segments(&Toolpath::default(), 0.1, 1).len(), 0);
    }
}
