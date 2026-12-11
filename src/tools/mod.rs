//! Extensible tool system.
//!
//! Tools are the agent's interface to the outside world. They can:
//! - Call external APIs
//! - Interact with the marketplace
//! - Execute sandboxed code (via WASM sandbox)
//! - Delegate tasks to other services
//! - Build new software and tools

pub mod builder;
pub mod builtin;
pub(crate) mod child_reaping;
pub mod execute;
pub mod mcp;
pub mod monty;
pub mod rate_limiter;
pub mod schema_validator;
pub(crate) mod sensitive;
pub mod wasm;

mod registry;
mod tool;

pub use builder::{
    BuildPhase, BuildRequirement, BuildResult, BuildSoftwareTool, BuilderConfig, Language,
    LlmSoftwareBuilder, NativeSoftwareBuilder, SoftwareBuilder, SoftwareType, Template,
    TemplateEngine, TemplateType, TestCase, TestHarness, TestResult, TestSuite, ValidationError,
    ValidationResult, WasmValidator,
};
pub use rate_limiter::RateLimiter;
pub use registry::{
    HostedToolLookupError, ImageToolsRegistration, RegisterJobToolsOptions, ToolRegistry,
    VisionToolsRegistration, WasmFromStorageRegistration,
};
pub use tool::{
    ApprovalContext, ApprovalRequirement, HostedToolCatalogSource, HostedToolEligibility,
    NativeTool, ParamName, SchemaPath, Tool, ToolDomain, ToolError, ToolFuture, ToolName,
    ToolOutput, ToolRateLimitConfig, redact_params, require_param, require_str,
    validate_tool_schema,
};
