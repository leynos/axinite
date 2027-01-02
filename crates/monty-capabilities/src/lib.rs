#![forbid(unsafe_code)]

//! The capability-projection kernel shared by production and Verus.
//!
//! A run's selected-tool table is an immutable, name-sorted slice of at most
//! [`MAX_SELECTED_TOOLS`] entries. Availability (`A`), the caller's request
//! (`R`) and schema validation (`V`) are bitmasks over that table. The selected
//! capability view is exactly `A ∩ R ∩ V`.
//!
//! `kernel.rs` is the single annotated source used by this crate and
//! `verus/monty_capabilities.rs`. Cargo compiles it through Verus's official
//! ghost-erasing macro, pinned to the verifier's source revision. The bridge
//! tests enforce the entrypoint and include contracts; no text is stripped.

#![deny(missing_docs)]

/// Maximum number of tools addressable by a `u64` capability mask.
pub const MAX_SELECTED_TOOLS: usize = 64;

// Both Cargo and the Verus entrypoint consume this file in its entirety.
use verus_builtin_macros::verus;
include!("kernel.rs");

/// Builds a mask from zero-based table indices, ignoring entries beyond the
/// 64-entry table.
///
/// This helper constructs inputs for [`project`]; it is not part of the proved
/// kernel.
pub fn mask_from_indices(indices: impl IntoIterator<Item = usize>) -> u64 {
    indices.into_iter().fold(0_u64, |mask, index| {
        if index < MAX_SELECTED_TOOLS {
            mask | (1_u64 << index)
        } else {
            mask
        }
    })
}

#[cfg(test)]
mod tests {
    //! Unit tests for the capability mask kernel.

    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn projection_is_exact_intersection() {
        let available = 0b1011_u64;
        let requested = 0b1110_u64;
        let validated = 0b0111_u64;
        assert_eq!(project(available, requested, validated), 0b0010);
    }

    #[test]
    fn projection_cannot_widen_any_input() {
        let available = 0b0101_u64;
        let requested = 0b1010_u64;
        let validated = u64::MAX;
        let view = project(available, requested, validated);
        assert!(is_subset(view, available));
        assert!(is_subset(view, requested));
        assert!(is_subset(view, validated));
    }

    #[test]
    fn omitted_request_clears_the_bit() {
        let full = u64::MAX;
        let without_tool_3 = full & !(1_u64 << 3);
        assert!(admits(project(full, full, full), 3));
        assert!(!admits(project(full, without_tool_3, full), 3));
    }

    #[test]
    fn index_beyond_table_is_never_admitted() {
        assert!(!admits(u64::MAX, 64));
        assert!(!admits(u64::MAX, u64::MAX));
    }

    #[test]
    fn mask_from_indices_ignores_out_of_table_entries() {
        assert_eq!(mask_from_indices([0, 2, 64, 200]), 0b101);
    }
}
