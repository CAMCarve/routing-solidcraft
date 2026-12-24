//! Keyhole slots: a keyhole bit plunges at each hole's centre to the full depth, runs a slot of
//! the given length and angle, comes back along it, and lifts straight out through the hole it
//! went in by, the only way its head can leave. A screw head hangs in the slot, under the lip the
//! bit's neck leaves above it.

use cad_values::{Vec2, Vec3};

use super::drill::{in_order, DRILL_CLEARANCE};
use super::offset::ToolSpec;
use super::order::CutOrder;
use super::{Move, Pass, Toolpath};

/// The longest slot, mm.
pub const MAX_SLOT_LENGTH: f64 = 1000.0;

/// The keyhole slot's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyholeSpec {
    /// The keyhole bit: its head's diameter, and its feeds.
    pub tool: ToolSpec,
    /// How tall the bit's head is, mm: the slot is at least this deep, or there is no lip.
    pub head_height: f64,
    /// The depth of the slot's floor below the stock's top, mm.
    pub depth: f64,
    /// The slot's length from the hole's centre to the far end's centre, mm.
    pub length: f64,
    /// The slot's direction, degrees anticlockwise from +X.
    pub angle_deg: f64,
    /// The order the slots are cut in.
    pub order: CutOrder,
}

/// Why [`keyhole`] refused its parameters or found nothing to cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyholeError {
    /// The depth, the head's height, the length or the angle is not a number that works.
    Invalid,
    /// The slot is shallower than the bit's head is tall: the head would stand out of the top, and
    /// leave no lip for a screw head to catch on.
    TooShallow {
        /// The slot's depth, mm.
        depth: f64,
        /// The head's height, mm.
        head: f64,
    },
    /// A feed is not positive.
    FeedNotPositive,
    /// No circles were picked.
    NoCircles,
}

impl std::fmt::Display for KeyholeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyholeError::Invalid => write!(
                f,
                "keyhole slot: the depth and the head's height must be above 0, and the length above 0 and at most {MAX_SLOT_LENGTH} mm"
            ),
            KeyholeError::TooShallow { depth, head } => write!(
                f,
                "keyhole slot: the slot is {depth} mm deep, less than the bit's {head} mm head is tall, so there is no lip for a screw head to catch on: cut it at least {head} mm deep"
            ),
            KeyholeError::FeedNotPositive => {
                f.write_str("keyhole slot: the feed and the plunge feed must be positive")
            }
            KeyholeError::NoCircles => f.write_str("keyhole slot: no circles to start slots at"),
        }
    }
}

impl std::error::Error for KeyholeError {}

impl KeyholeSpec {
    /// The spec's checks. The comparisons are negated, so NaN is refused too.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), KeyholeError> {
        if !(self.depth > 0.0
            && self.depth.is_finite()
            && self.head_height > 0.0
            && self.head_height.is_finite()
            && self.length > 0.0
            && self.length <= MAX_SLOT_LENGTH
            && self.angle_deg.is_finite())
        {
            return Err(KeyholeError::Invalid);
        }
        if !(self.depth >= self.head_height) {
            return Err(KeyholeError::TooShallow {
                depth: self.depth,
                head: self.head_height,
            });
        }
        if !(self.tool.feed > 0.0 && self.tool.plunge_feed > 0.0) {
            return Err(KeyholeError::FeedNotPositive);
        }
        Ok(())
    }
}

/// A slot from each circle's centre: rapid above it, plunge to the depth in one go (a keyhole bit
/// can't step down: its neck would cut the lip away), feed out along the slot and back, and the
/// pass ends over the centre, where the retract lifts the head out.
pub fn keyhole(circles: &[(Vec2, f64)], p: &KeyholeSpec) -> Result<Toolpath, KeyholeError> {
    p.validate()?;
    if circles.is_empty() {
        return Err(KeyholeError::NoCircles);
    }
    let (sin, cos) = cad_geom::det::sin_cos(p.angle_deg.to_radians());
    let along = Vec2::new(cos, sin) * p.length;
    let passes = in_order(circles.iter().map(|(c, _)| *c).collect(), p.order)
        .into_iter()
        .map(|c| {
            let end = c + along;
            Pass {
                moves: vec![
                    Move {
                        to: Vec3::new(c.x, c.y, DRILL_CLEARANCE),
                        rapid: true,
                    },
                    Move {
                        to: Vec3::new(c.x, c.y, -p.depth),
                        rapid: false,
                    },
                    Move {
                        to: Vec3::new(end.x, end.y, -p.depth),
                        rapid: false,
                    },
                    Move {
                        to: Vec3::new(c.x, c.y, -p.depth),
                        rapid: false,
                    },
                ],
            }
        })
        .collect();
    Ok(Toolpath {
        passes,
        dwell_s: 0.0,
        dwell_each_peck: false,
        warnings: Vec::new(),
        notes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> KeyholeSpec {
        KeyholeSpec {
            tool: ToolSpec {
                diameter: 9.525,
                feed: 600.0,
                plunge_feed: 250.0,
                ..ToolSpec::default()
            },
            head_height: 3.175,
            depth: 8.0,
            length: 12.0,
            angle_deg: 90.0,
            order: CutOrder::AsSelected,
        }
    }

    /// Each slot: over the centre, straight down to the depth, out along the angle by the length,
    /// back to the centre, and nothing else, so the bit lifts out where it went in.
    #[test]
    fn a_slot_plunges_runs_out_and_comes_back() {
        let circles = [(Vec2::new(10.0, 5.0), 2.0), (Vec2::new(50.0, 5.0), 2.0)];
        let t = keyhole(&circles, &spec()).unwrap();
        assert_eq!(t.passes.len(), 2);
        let close =
            |a: Vec3, b: Vec3| (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 1e-9;
        let first = &t.passes[0].moves;
        assert_eq!(first.len(), 4);
        assert!(first[0].rapid && close(first[0].to, Vec3::new(10.0, 5.0, DRILL_CLEARANCE)));
        assert!(!first[1].rapid && close(first[1].to, Vec3::new(10.0, 5.0, -8.0)));
        assert!(
            close(first[2].to, Vec3::new(10.0, 17.0, -8.0)),
            "{:?}",
            first[2].to
        );
        assert!(close(first[3].to, Vec3::new(10.0, 5.0, -8.0)));
        assert!(close(t.passes[1].moves[2].to, Vec3::new(50.0, 17.0, -8.0)));
    }

    #[test]
    fn a_slot_shallower_than_the_head_or_unworkable_is_refused() {
        let circles = [(Vec2::new(0.0, 0.0), 2.0)];
        let shallow = KeyholeSpec {
            depth: 3.0,
            ..spec()
        };
        assert_eq!(
            keyhole(&circles, &shallow),
            Err(KeyholeError::TooShallow {
                depth: 3.0,
                head: 3.175
            })
        );
        for bad in [
            KeyholeSpec {
                length: 0.0,
                ..spec()
            },
            KeyholeSpec {
                length: f64::NAN,
                ..spec()
            },
            KeyholeSpec {
                length: MAX_SLOT_LENGTH + 1.0,
                ..spec()
            },
            KeyholeSpec {
                depth: f64::INFINITY,
                ..spec()
            },
            KeyholeSpec {
                head_height: 0.0,
                ..spec()
            },
            KeyholeSpec {
                angle_deg: f64::NAN,
                ..spec()
            },
        ] {
            assert_eq!(
                keyhole(&circles, &bad),
                Err(KeyholeError::Invalid),
                "{bad:?}"
            );
        }
        let mut no_feed = spec();
        no_feed.tool.plunge_feed = 0.0;
        assert_eq!(
            keyhole(&circles, &no_feed),
            Err(KeyholeError::FeedNotPositive)
        );
        assert_eq!(keyhole(&[], &spec()), Err(KeyholeError::NoCircles));
    }
}
