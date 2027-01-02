//! Provider credential validation port for setup writes.
//!
//! [`SetupProviderValidator`] exposes two hooks: `normalize` runs before
//! planning over submitted operations, and `validate` runs after planning and
//! before the first effect over the complete ordered effect list. Neither hook
//! may write. [`ProviderValidationError::Unavailable`] stops the submission
//! before any write, while [`ProviderValidationError::Rejected`] carries a
//! value-free category and field. [`NoopProviderValidator`] is the default used
//! by tests. The manager calls the port from `setup_apply`; the shipped
//! implementation is
//! `crate::extensions::adapters::TelegramProviderValidator`.

use core::future::Future;
use core::pin::Pin;

use super::policy::PlannedEffect;

/// Stable category for a provider that definitively refused a credential.
pub const TOKEN_REJECTED_CATEGORY: &str = "token_rejected";

/// Why a provider check failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderValidationError {
    /// The provider definitively rejected a declared field.
    Rejected {
        /// Stable, value-free category.
        category: &'static str,
        /// Declared field that was rejected.
        field: String,
    },
    /// The check could not complete; no value may be written.
    Unavailable(String),
}

/// Boxed future used at the dyn-safe provider-validator boundary.
pub type ProviderValidationFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(), ProviderValidationError>> + Send + 'a>>;

/// Validate planned credential writes before any effect executes.
pub trait SetupProviderValidator: Send + Sync {
    /// Validate every planned secret write.
    ///
    /// # Parameters
    ///
    /// - `extension` is the name of the extension being configured.
    /// - `effects` is the complete ordered effect list, including endpoint
    ///   operations and `KeepSecret`. Implementations select the writes they
    ///   own and leave every other effect untouched.
    ///
    /// # Returns
    ///
    /// `Ok(())` when every owned write is acceptable. An implementation must
    /// not perform the write itself; the caller executes the plan afterwards.
    ///
    /// # Errors
    ///
    /// `ProviderValidationError::Rejected` reports a definitive refusal with a
    /// stable category and field, while `Unavailable` reports a check that
    /// could not complete. Both stop the submission before the first write.
    fn validate<'a>(
        &'a self,
        extension: &'a str,
        effects: &'a [PlannedEffect],
    ) -> ProviderValidationFuture<'a>;

    /// Apply provider-specific normalization to submitted operations.
    ///
    /// # Parameters
    ///
    /// - `extension` is the name of the extension being configured. An
    ///   implementation must leave other extensions' operations untouched,
    ///   even when the field name looks like one it owns.
    /// - `operations` is the submitted operation list before validation and
    ///   planning.
    ///
    /// The default performs no changes. Implementations must only rewrite the
    /// fields they own, and only for the extension that owns them.
    fn normalize(&self, _extension: &str, _operations: &mut [super::model::SetupOperation]) {}
}

/// A validator that performs no provider checks.
#[derive(Debug, Default)]
pub struct NoopProviderValidator;

impl SetupProviderValidator for NoopProviderValidator {
    fn validate<'a>(
        &'a self,
        _extension: &'a str,
        _effects: &'a [PlannedEffect],
    ) -> ProviderValidationFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}
