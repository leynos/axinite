//! Resolution of the implementations a caller advertised.

use super::*;

/// Resolve `requested` to the implementations advertised for this turn.
///
/// `advertised` is the caller's per-turn snapshot from name to implementation.
/// A name outside it was never offered, and a name whose registered
/// implementation is no longer the advertised one was replaced after it was
/// offered. Both are refused: a name alone does not identify a tool.
///
/// # Errors
///
/// Returns [`SelectionError`] for a name outside the snapshot, a name the
/// registry no longer resolves, or a replaced implementation.
pub async fn advertised_entries(
    tools: &ToolRegistry,
    advertised: &HashMap<String, Arc<dyn Tool>>,
    requested: &[String],
) -> Result<Vec<ToolEntry>, SelectionError> {
    // Refuse an oversized request before allocating or resolving anything;
    // the table constructor applies the same limit later for other callers.
    if requested.len() > MAX_SELECTED_TOOLS {
        return Err(SelectionError::TooMany {
            count: requested.len(),
            max: MAX_SELECTED_TOOLS,
        });
    }
    let mut entries = Vec::with_capacity(requested.len());
    for name in requested {
        let Some(pinned) = advertised.get(name) else {
            return Err(SelectionError::OutsideCallerAuthority { name: name.clone() });
        };
        let current = tools
            .get(name)
            .await
            .ok_or_else(|| SelectionError::Unknown { name: name.clone() })?;
        if !Arc::ptr_eq(&current, pinned) {
            return Err(SelectionError::Replaced { name: name.clone() });
        }
        entries.push(ToolEntry::new(Arc::clone(pinned)));
    }
    Ok(entries)
}
