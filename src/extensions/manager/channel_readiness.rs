//! Auth-readiness helpers for tool and channel listings.
//!
//! Credential availability from an auth section is token-authoritative: the
//! access token is the signal, and intermediate OAuth client fields do not
//! newly block a token-authenticated extension. Declaration readiness,
//! including endpoints and secret-store errors, is owned by `SetupSnapshot`;
//! `channel_state` combines the two.

use crate::extensions::ToolAuthState;

use super::ExtensionManager;

impl ExtensionManager {
    /// Auth readiness when the tool declares an auth section: driven by the
    /// presence of the access token (stored secret or env var).
    pub(super) async fn auth_section_state(
        &self,
        auth: &crate::tools::wasm::AuthCapabilitySchema,
    ) -> ToolAuthState {
        let stored = match self.secrets.exists(&self.user_id, &auth.secret_name).await {
            Ok(stored) => stored,
            // A store read failure must not be folded into "no token": with
            // an environment token present that would report Ready from an
            // unreadable backend.
            Err(_) => return ToolAuthState::NeedsSetup,
        };
        let has_token = stored
            || auth.env_var.as_ref().is_some_and(|v| {
                {
                    #[expect(clippy::disallowed_methods, reason = "FIXME: migrate to EnvContext, see https://github.com/leynos/axinite/issues/333")]
                    std::env::var(v)
                }
                .is_ok()
            });
        if has_token {
            ToolAuthState::Ready
        } else if auth.oauth.is_some() {
            ToolAuthState::NeedsAuth
        } else {
            ToolAuthState::NeedsSetup
        }
    }
}
