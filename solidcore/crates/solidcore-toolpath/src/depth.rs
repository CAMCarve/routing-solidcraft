//! Splitting a cut depth into passes: equal ones from the tool's pass depth (upstream's), or as
//! a toolpath sets them ([`Passes`], CAMCarve/routing#71).
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`pass_depths`).
//!
//! | Rust          | Upstream      |
//! |---------------|---------------|
//! | [`pass_depths`] | `pass_depths` |
//!
//! Deviations: a non-finite depth, or a pass step that is not positive and finite, gives no
//! passes: upstream divided the depth by the step and hung or overflowed on a zero or
//! non-finite one. The formula is upstream's otherwise. [`Passes`] and [`depths_of`] are ours.

/// Equal pass depths (each at most `pass_depth`) from the top down to `depth`, evenly spread:
/// the deepest even split into whole passes.
pub fn pass_depths(depth: f64, pass_depth: f64) -> Vec<f64> {
    if !depth.is_finite() || !pass_depth.is_finite() || pass_depth <= 0.0 {
        return Vec::new();
    }
    let n = (depth / pass_depth - 1e-9).ceil().max(1.0) as usize;
    (1..=n).map(|k| depth * k as f64 / n as f64).collect()
}

/// How a cut's depth is split into passes.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Passes {
    /// Equal passes, each at most the tool's pass depth ([`pass_depths`]).
    #[default]
    Tool,
    /// This many equal passes.
    Count(usize),
    /// Equal passes from the tool's pass depth down to this far above the cut's bottom, then one
    /// last pass this thick, mm.
    Last(f64),
    /// Each pass's depth from the top, mm, deepest last; one more at the cut's depth when the
    /// last is above it.
    Each(Vec<f64>),
}

/// Why a [`Passes`] can't cut a depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassesError {
    /// A number of passes below one.
    NoPasses,
    /// A last pass that is not thinner than the cut, or not more than nothing.
    LastPassTooThick,
    /// No pass depths listed.
    NoDepths,
    /// A pass depth that is not above nothing and below the one after it.
    DepthsOutOfOrder,
    /// A pass depth below the cut's bottom.
    DepthBelowCut,
}

impl std::fmt::Display for PassesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PassesError::NoPasses => "the number of passes must be at least 1",
            PassesError::LastPassTooThick => {
                "the last pass must be thicker than nothing and thinner than the cut"
            }
            PassesError::NoDepths => "list the depth of at least one pass",
            PassesError::DepthsOutOfOrder => {
                "the pass depths must be more than nothing, each deeper than the one before"
            }
            PassesError::DepthBelowCut => "a pass depth is deeper than the cut",
        })
    }
}

impl Passes {
    /// Whether these passes can cut `depth`.
    pub fn check(&self, depth: f64) -> Result<(), PassesError> {
        match self {
            Passes::Tool => Ok(()),
            Passes::Count(n) if *n < 1 => Err(PassesError::NoPasses),
            Passes::Count(_) => Ok(()),
            Passes::Last(t) if t.is_finite() && *t > 0.0 && *t < depth => Ok(()),
            Passes::Last(_) => Err(PassesError::LastPassTooThick),
            Passes::Each(list) => {
                let Some(last) = list.last() else {
                    return Err(PassesError::NoDepths);
                };
                let rising = list.iter().all(|d| d.is_finite() && *d > 0.0)
                    && list.windows(2).all(|w| w[1] > w[0]);
                if !rising {
                    Err(PassesError::DepthsOutOfOrder)
                } else if *last > depth {
                    Err(PassesError::DepthBelowCut)
                } else {
                    Ok(())
                }
            }
        }
    }
}

/// The pass depths `passes` gives a cut `depth` deep, with a tool that takes `pass_depth` a
/// pass; the last is `depth`. None when [`Passes::check`] refuses them.
pub fn depths_of(depth: f64, pass_depth: f64, passes: &Passes) -> Vec<f64> {
    if !depth.is_finite() || passes.check(depth).is_err() {
        return Vec::new();
    }
    match passes {
        Passes::Tool => pass_depths(depth, pass_depth),
        Passes::Count(n) => (1..=*n).map(|k| depth * k as f64 / *n as f64).collect(),
        Passes::Last(t) => {
            let mut out = pass_depths(depth - t, pass_depth);
            if out.is_empty() {
                return out;
            }
            out.push(depth);
            out
        }
        Passes::Each(list) => {
            let mut out = list.clone();
            if out.last().is_some_and(|d| *d < depth) {
                out.push(depth);
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{depths_of, pass_depths, Passes, PassesError};

    /// Hand-checked: each way of setting the passes of a 6 mm cut with a tool that takes 2.5 mm
    /// a pass (three passes of 2 mm from the tool).
    #[test]
    fn passes_are_set_by_the_tool_a_count_a_last_pass_or_each() {
        assert_eq!(depths_of(6.0, 2.5, &Passes::Tool), vec![2.0, 4.0, 6.0]);
        assert_eq!(
            depths_of(6.0, 2.5, &Passes::Count(4)),
            vec![1.5, 3.0, 4.5, 6.0]
        );
        assert_eq!(depths_of(6.0, 2.5, &Passes::Count(1)), vec![6.0]);
        // 5.5 mm in passes of at most 2.5 (three of 5.5/3), then the last 0.5 mm.
        let last = depths_of(6.0, 2.5, &Passes::Last(0.5));
        let want = [5.5 / 3.0, 11.0 / 3.0, 5.5, 6.0];
        assert!(
            last.len() == 4 && last.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12),
            "{last:?}"
        );
        assert_eq!(
            depths_of(6.0, 2.5, &Passes::Each(vec![1.0, 4.0])),
            vec![1.0, 4.0, 6.0]
        );
        assert_eq!(
            depths_of(6.0, 2.5, &Passes::Each(vec![3.0, 6.0])),
            vec![3.0, 6.0]
        );
    }

    /// Settings that can't cut the depth are refused, and give no passes.
    #[test]
    fn passes_that_cannot_cut_the_depth_are_refused() {
        for (passes, why) in [
            (Passes::Count(0), PassesError::NoPasses),
            (Passes::Last(6.0), PassesError::LastPassTooThick),
            (Passes::Last(0.0), PassesError::LastPassTooThick),
            (Passes::Last(f64::NAN), PassesError::LastPassTooThick),
            (Passes::Each(vec![]), PassesError::NoDepths),
            (Passes::Each(vec![2.0, 2.0]), PassesError::DepthsOutOfOrder),
            (Passes::Each(vec![3.0, 1.0]), PassesError::DepthsOutOfOrder),
            (Passes::Each(vec![-1.0, 2.0]), PassesError::DepthsOutOfOrder),
            (
                Passes::Each(vec![f64::INFINITY]),
                PassesError::DepthsOutOfOrder,
            ),
            (Passes::Each(vec![2.0, 7.0]), PassesError::DepthBelowCut),
        ] {
            assert_eq!(passes.check(6.0), Err(why), "{passes:?}");
            assert!(depths_of(6.0, 2.5, &passes).is_empty(), "{passes:?}");
        }
    }

    #[test]
    fn pass_depths_split_the_depth_evenly() {
        // Hand-checked: 1 mm in steps of at most 0.5 is two passes at 0.5 and 1.0; 0.6 mm in
        // steps of at most 0.5 is two at 0.3 and 0.6; 1 mm in steps of at most 0.3 is four
        // quarters, the ceil of 3.33.
        assert_eq!(pass_depths(1.0, 0.5), vec![0.5, 1.0]);
        assert_eq!(pass_depths(0.6, 0.5), vec![0.3, 0.6]);
        assert_eq!(pass_depths(1.0, 0.3), vec![0.25, 0.5, 0.75, 1.0]);
        // A depth already inside one step is one pass at the depth.
        assert_eq!(pass_depths(0.4, 0.5), vec![0.4]);
    }

    #[test]
    fn hostile_steps_and_depths_give_no_passes() {
        // New (Carvepath hung or overflowed on these): a zero or negative step, and any
        // non-finite depth or step.
        assert!(pass_depths(1.0, 0.0).is_empty());
        assert!(pass_depths(1.0, -0.5).is_empty());
        assert!(pass_depths(f64::NAN, 0.5).is_empty());
        assert!(pass_depths(f64::INFINITY, 0.5).is_empty());
        assert!(pass_depths(1.0, f64::INFINITY).is_empty());
    }
}
