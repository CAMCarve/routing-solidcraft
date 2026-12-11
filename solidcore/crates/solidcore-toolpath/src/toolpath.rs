//! The result of one CAM operation: the passes the machine cuts, in order, and the warnings
//! about what the parameters could not give.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Operation`).
//!
//! | Rust       | Upstream    |
//! |------------|-------------|
//! | [`Toolpath`] | `Operation` |
//!
//! Deviations: upstream's `Operation` also carries the operation's name, the tool it was cut
//! with and a dwell time; those are the feature crate's (P2), which owns the tool library and
//! the machine's post. Upstream's passes are `Pass`es of `Move`s, each a point and a flag for
//! rapid or feed; the maths models no move types: a pass is its points as drawn, every one a
//! feed move (as upstream's `Pass::cut` fed them), and the joining moves between passes are
//! [`joined_by_travel`]'s, as the G-code writer's are.

use cad_values::Vec3;

/// The result of one CAM operation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Toolpath {
    /// The passes, in cutting order, each as its points once each.
    pub passes: Vec<Vec<Vec3>>,
    /// What the parameters could not give, as the caller's messages (upstream's `Operation`
    /// warnings, verbatim).
    pub warnings: Vec<String>,
}

impl Toolpath {
    /// The deepest point of any pass, mm below the top (upstream's `Operation::deepest`).
    pub fn deepest(&self) -> f64 {
        self.passes
            .iter()
            .flatten()
            .map(|q| -q.z)
            .fold(0.0, f64::max)
    }
}
