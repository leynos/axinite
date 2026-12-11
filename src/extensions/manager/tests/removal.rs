//! Removing an MCP server must leave a built-in of similar name alone.

use std::sync::Arc;
use std::time::Duration;

use crate::context::JobContext;
use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput, ToolRegistry};

struct Named(&'static str);

impl NativeTool for Named {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        "removal test tool"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success(serde_json::Value::Null, Duration::ZERO))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

/// A server named `exec` must not unregister the built-in `exec_code`.
#[tokio::test]
async fn removing_an_mcp_server_spares_the_protected_builtin() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register_sync(Arc::new(Named("exec_code")));
    registry.register_sync(Arc::new(Named("exec_lookup")));
    let directory = tempfile::tempdir().expect("temp dir");
    let manager = super::make_manager_with_registry(
        directory.path().join("tools"),
        directory.path().join("channels"),
        Arc::clone(&registry),
    );

    // The config removal may fail without an installed config entry; the
    // registry cleanup happens first and is what this test asserts.
    let _ = manager.remove_mcp("exec").await;

    assert!(
        registry.has("exec_code").await,
        "the protected built-in must remain registered"
    );
    assert!(
        !registry.has("exec_lookup").await,
        "the server's own tool must be removed"
    );
}
