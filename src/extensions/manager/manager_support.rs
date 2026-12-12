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

impl crate::extensions::ExtensionManager {
    /// Resolve the installed name for an extension.
    ///
    /// WASM tool and channel files are matched case-insensitively, so a
    /// submission or removal for `Telegram` addresses the installed
    /// `telegram` identity. Kinds without an installed file keep their
    /// validated name.
    ///
    /// # Parameters
    ///
    /// - `name` is the requested extension name.
    ///
    /// # Returns
    ///
    /// The on-disk stem when a matching `.wasm` file exists, otherwise the
    /// validated name.
    ///
    /// # Errors
    ///
    /// A name containing a path separator or traversal characters is
    /// rejected.
    pub(super) async fn canonical_extension_name(
        &self,
        name: &str,
    ) -> Result<String, crate::extensions::ExtensionError> {
        Self::validate_extension_name(name)?;
        for dir in [&self.wasm_tools_dir, &self.wasm_channels_dir] {
            let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
                continue;
            };
            while let Ok(Some(entry)) = entries.next_entry().await {
                let file_name = entry.file_name();
                let Some(stem) = file_name
                    .to_str()
                    .and_then(|file| file.strip_suffix(".wasm"))
                else {
                    continue;
                };
                if stem.eq_ignore_ascii_case(name) {
                    return Ok(stem.to_string());
                }
            }
        }
        Ok(name.to_string())
    }
}
