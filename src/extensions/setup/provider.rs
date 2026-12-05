//! Provider credential validation port for setup writes.

use core::future::Future;
use core::pin::Pin;

use super::policy::PlannedEffect;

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
    /// Validate every planned secret write. An error must stop the submission
    /// before the first write.
    fn validate<'a>(&'a self, effects: &'a [PlannedEffect]) -> ProviderValidationFuture<'a>;
}

/// A validator that performs no provider checks.
#[derive(Debug, Default)]
pub struct NoopProviderValidator;

impl SetupProviderValidator for NoopProviderValidator {
    fn validate<'a>(&'a self, _effects: &'a [PlannedEffect]) -> ProviderValidationFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}
