//! Small helpers shared by the extension manager.

/// Infer the extension kind from a download URL.
///
/// # Parameters
///
/// - `url` is the download URL from a registry entry or discovery result.
///
/// # Returns
///
/// [`ExtensionKind::WasmTool`](crate::extensions::ExtensionKind::WasmTool)
/// when the URL ends with `.wasm` or `.tar.gz`, and
/// [`ExtensionKind::McpServer`](crate::extensions::ExtensionKind::McpServer)
/// otherwise. The check is literal suffix matching, not URL parsing.
pub fn infer_kind_from_url(url: &str) -> crate::extensions::ExtensionKind {
    if url.ends_with(".wasm") || url.ends_with(".tar.gz") {
        crate::extensions::ExtensionKind::WasmTool
    } else {
        crate::extensions::ExtensionKind::McpServer
    }
}
