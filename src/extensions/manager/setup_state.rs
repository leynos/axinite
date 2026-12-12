//! Declarations and stored state for one installed extension.
//!
//! [`SetupSnapshot`] pairs typed declarations with credential and endpoint
//! status read by
//! `setup_schema`, which builds the snapshot.
//! Readiness and blockers are derived from that same snapshot: required fields
//! and declared endpoints must be satisfied, stale or corrupt optional fields
//! still block, and an absent optional field does not. A store failure is
//! surfaced as an error, never as an empty snapshot.

use crate::extensions::setup::{
    CredentialName, EndpointName, EndpointState, EndpointStatus, FieldKey, SetupField,
};

/// Why one declared field does not satisfy its declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockerReason {
    /// No secret value or endpoint binding is stored.
    Missing,
    /// A stored binding no longer matches its declaration.
    Stale,
    /// A stored binding cannot be authenticated.
    Corrupt,
}

impl BlockerReason {
    /// Stable, value-free category for responses and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Stale => "stale",
            Self::Corrupt => "corrupt",
        }
    }
}

impl From<EndpointState> for BlockerReason {
    fn from(state: EndpointState) -> Self {
        match state {
            EndpointState::Stale => Self::Stale,
            EndpointState::Corrupt => Self::Corrupt,
            EndpointState::Missing | EndpointState::Configured => Self::Missing,
        }
    }
}

/// The authentication requirement read from a tool's capabilities.
///
/// Stored in the snapshot so readiness and listing do not re-read the
/// manifest and cannot disagree with the declarations from the same read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthRequirement {
    /// Secret name holding the access token.
    pub secret_name: String,
    /// Environment variable consulted before the user is prompted.
    pub env_var: Option<String>,
    /// Whether the tool offers an OAuth flow.
    pub has_oauth: bool,
}

impl AuthRequirement {
    /// Build the requirement from a capabilities auth section.
    pub fn from_schema(auth: &crate::tools::wasm::AuthCapabilitySchema) -> Self {
        Self {
            secret_name: auth.secret_name.clone(),
            env_var: auth.env_var.clone(),
            has_oauth: auth.oauth.is_some(),
        }
    }
}

/// One declaration that currently blocks readiness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupBlocker {
    field: FieldKey,
    reason: BlockerReason,
}

impl SetupBlocker {
    /// The blocking declaration.
    pub fn field(&self) -> &FieldKey {
        &self.field
    }

    /// Why the declaration is unsatisfied.
    pub fn reason(&self) -> BlockerReason {
        self.reason
    }
}

/// State of one declared credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretStatus {
    pub(super) name: CredentialName,
    pub(super) provided: bool,
}

impl SecretStatus {
    /// The declared credential name.
    pub fn name(&self) -> &CredentialName {
        &self.name
    }

    /// Whether a value is stored for this credential.
    pub fn provided(&self) -> bool {
        self.provided
    }
}

/// Declarations plus the state read for every declared field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupSnapshot {
    pub(super) kind: crate::extensions::ExtensionKind,
    pub(super) declarations: Vec<SetupField>,
    pub(super) secrets: Vec<SecretStatus>,
    pub(super) endpoints: Vec<EndpointStatus>,
    pub(super) auth: Option<AuthRequirement>,
}

impl SetupSnapshot {
    /// The installed extension kind read with the declarations.
    pub fn kind(&self) -> crate::extensions::ExtensionKind {
        self.kind
    }

    /// The manifest's typed declarations, in declaration order.
    pub fn declarations(&self) -> &[SetupField] {
        &self.declarations
    }

    /// Stored state of every declared credential.
    pub fn secret_statuses(&self) -> &[SecretStatus] {
        &self.secrets
    }

    /// The tool authentication requirement, when one is declared.
    pub fn auth(&self) -> Option<&AuthRequirement> {
        self.auth.as_ref()
    }

    /// Stored state of every declared endpoint, in declaration order.
    pub fn endpoint_statuses(&self) -> &[EndpointStatus] {
        &self.endpoints
    }

    /// Whether a credential is stored, or `None` when it is not declared.
    pub fn secret_provided(&self, name: &CredentialName) -> Option<bool> {
        self.secrets
            .iter()
            .find(|status| status.name == *name)
            .map(SecretStatus::provided)
    }

    /// The state of a declared endpoint, or `None` when it is not declared.
    pub fn endpoint_state(&self, name: &EndpointName) -> Option<EndpointState> {
        self.endpoints
            .iter()
            .find(|status| status.field() == name)
            .map(EndpointStatus::state)
    }

    /// The empty snapshot used when a read-back fails.
    ///
    /// Its declarations are empty, so `ready` is vacuously true; callers must
    /// consult `SetupApplication::readiness_known` before trusting it.
    pub fn unknown() -> Self {
        Self {
            // Placeholder: callers must consult `readiness_known` before using
            // any field of an unknown snapshot.
            kind: crate::extensions::ExtensionKind::WasmTool,
            declarations: Vec::new(),
            secrets: Vec::new(),
            endpoints: Vec::new(),
            auth: None,
        }
    }

    /// Whether every declaration is satisfied.
    ///
    /// An optional endpoint may be absent, but a stored binding that is stale
    /// or corrupt always blocks readiness, because its state is ambiguous.
    pub fn ready(&self) -> bool {
        self.blockers().is_empty()
    }

    /// Whether every endpoint declaration is satisfied.
    ///
    /// Authentication never relaxes an endpoint requirement, so callers that
    /// treat a token as authoritative for credentials still consult this.
    pub fn endpoints_ready(&self) -> bool {
        self.blockers()
            .iter()
            .all(|blocker| !matches!(blocker.field(), FieldKey::Endpoint(_)))
    }

    /// Whether every credential declaration is satisfied.
    pub fn secrets_ready(&self) -> bool {
        self.blockers()
            .iter()
            .all(|blocker| !matches!(blocker.field(), FieldKey::Secret(_)))
    }

    /// Every declaration that currently blocks readiness.
    pub fn blockers(&self) -> Vec<SetupBlocker> {
        let mut blockers = Vec::new();
        for field in &self.declarations {
            if let Some(reason) = self.blocker_for(field) {
                blockers.push(SetupBlocker {
                    field: field.key(),
                    reason,
                });
            }
        }
        blockers
    }

    fn blocker_for(&self, field: &SetupField) -> Option<BlockerReason> {
        match field {
            SetupField::Secret(secret) => self.secret_blocker(secret),
            SetupField::Endpoint(endpoint) => self.endpoint_blocker(endpoint),
        }
    }

    fn secret_blocker(
        &self,
        secret: &crate::extensions::setup::SecretField,
    ) -> Option<BlockerReason> {
        if secret.optional || self.secret_provided(&secret.name) == Some(true) {
            return None;
        }
        Some(BlockerReason::Missing)
    }

    fn endpoint_blocker(
        &self,
        endpoint: &crate::extensions::setup::EndpointField,
    ) -> Option<BlockerReason> {
        match self.endpoint_state(&endpoint.name) {
            Some(EndpointState::Configured) => None,
            Some(EndpointState::Missing) if endpoint.optional => None,
            Some(state) => Some(BlockerReason::from(state)),
            None if endpoint.optional => None,
            None => Some(BlockerReason::Missing),
        }
    }
}
