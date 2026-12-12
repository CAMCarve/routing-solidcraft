//! The fingerprint of a toolpath's inputs (plan §5.1, P3.3): the digest of everything the
//! toolpath was last computed from — its sources' exact geometry, its parameters and tool, and the
//! setups — so a design can tell whether the toolpath is still up to date.
//!
//! The digest itself is taken by the document (`doc`'s `routing_fingerprint`), which holds the
//! design's geometry; what this crate holds is the value a design saves: a SHA-256 digest written
//! as 64 lowercase hex digits. Carvepath hashed with FNV-1a (`fnv_hex`, `job.rs` at `78e6a0c`);
//! the inventory chose a proper digest instead, and ported Carvepath's *rules* for what counts as
//! a change (`doc`'s `routing_fingerprint`).

use serde::{Deserialize, Serialize};

use crate::{RoutingError, err};

/// How many hex digits a fingerprint holds: a SHA-256 digest.
pub const FINGERPRINT_HEX_LEN: usize = 64;

/// A toolpath's fingerprint of its inputs when its result was last computed (plan §5.1's
/// `inputs`): a SHA-256 digest in [`FINGERPRINT_HEX_LEN`] lowercase hex digits. A toolpath never
/// computed has none; the document compares it with the inputs as they are now.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Fingerprint(String);

impl Fingerprint {
    /// The digest, as hex digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Read a saved value: exactly [`FINGERPRINT_HEX_LEN`] lowercase hex digits. A file holding
    /// anything else is damaged or hostile, and the load path refuses it the way the source
    /// bounds are (`doc`'s routing section calls this).
    ///
    /// # Errors
    ///
    /// With [`RoutingError`] when `text` is not a fingerprint.
    pub fn parse(text: &str) -> Result<Self, RoutingError> {
        if is_fingerprint(text) {
            return Ok(Self(text.to_string()));
        }
        // A hostile file may hold a megabyte where the digest is: the message shows a head of it.
        let shown: String = text.chars().take(20).collect();
        err(format!("a toolpath fingerprint is {FINGERPRINT_HEX_LEN} hex digits, not `{shown}`"))
    }
}

/// Whether `text` is a fingerprint: exactly [`FINGERPRINT_HEX_LEN`] lowercase hex digits.
pub fn is_fingerprint(text: &str) -> bool {
    text.len() == FINGERPRINT_HEX_LEN && text.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic)]
    use super::*;

    #[test]
    fn fingerprints_are_sixty_four_lowercase_hex_digits() {
        let good = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
        assert!(is_fingerprint(good));
        assert_eq!(Fingerprint::parse(good).unwrap_or_else(|e| panic!("{e}")).as_str(), good);
        // One digit short, one long, an uppercase digit, a space, and a very long string are not.
        assert!(!is_fingerprint(&good[..FINGERPRINT_HEX_LEN - 1]));
        assert!(!is_fingerprint(&format!("{good}0")));
        assert!(!is_fingerprint(&good.to_uppercase()));
        assert!(!is_fingerprint(&format!(" {good}")));
        let giant = "0".repeat(1_000_000);
        assert!(!is_fingerprint(&giant), "a hostile file's giant string is refused");
        let e = match Fingerprint::parse(&giant) {
            Err(e) => e,
            Ok(_) => panic!("a giant string is not a fingerprint"),
        };
        assert!(e.0.len() < 100, "the refusal message stays small: {}", e.0);
    }
}
