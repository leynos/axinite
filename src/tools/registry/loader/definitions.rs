//! Tool definitions paired with the implementations that produced them.

use super::*;

impl ToolRegistry {
    /// Tool definitions paired with the implementations that produced them.
    ///
    /// Both halves come from one locked read, so a definition and its
    /// implementation cannot be separated by a replacement under the same
    /// name. Callers that authorise by identity must use this rather than a
    /// definitions call followed by per-name lookups.
    pub async fn tool_definitions_with_impls(&self) -> Vec<(ToolDefinition, Arc<dyn Tool>)> {
        let tools = self.tools.read().await;
        let mut entries: Vec<(ToolDefinition, Arc<dyn Tool>)> = tools
            .values()
            .map(|tool| {
                (
                    ToolDefinition {
                        name: tool.name().to_string(),
                        description: tool.description().to_string(),
                        parameters: tool.parameters_schema(),
                    },
                    Arc::clone(tool),
                )
            })
            .collect();
        entries.sort_unstable_by(|left, right| left.0.name.cmp(&right.0.name));
        entries
    }
}
