//! Resolution of the helper executable the supervisor launches.

use std::path::{Path, PathBuf};

use crate::config::EnvContext;

use super::RunError;

/// Name of the executable the parent looks for.
pub const HELPER_NAME: &str = "axinite-monty-helper";

/// Environment variable that overrides helper resolution.
pub const HELPER_ENV: &str = "AXINITE_MONTY_HELPER";

/// A resolved helper executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperProgram(PathBuf);

impl HelperProgram {
    /// Uses an explicit executable path.
    ///
    /// # Parameters
    ///
    /// - `path`: the helper path, stored without checking that it exists.
    ///
    /// # Returns
    ///
    /// A program that launches exactly that path.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// Resolves the helper from the ambient environment, then beside the
    /// parent executable.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::HelperUnavailable`] when no executable can be
    /// resolved.
    pub fn resolve() -> Result<Self, RunError> {
        Self::resolve_from(&EnvContext::capture_ambient())
    }

    /// Resolves the helper from an environment snapshot, then beside the
    /// parent executable.
    ///
    /// The snapshot supplies [`HELPER_ENV`]; process environment reads stay
    /// behind [`EnvContext`] so a test can supply its own view.
    ///
    /// # Parameters
    ///
    /// - `env`: the environment snapshot supplying [`HELPER_ENV`].
    ///
    /// # Returns
    ///
    /// The override when it is absolute, otherwise the sibling beside the
    /// running executable.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::HelperUnavailable`] for a relative override or when
    /// no sibling executable exists. A relative override does not fall back to
    /// the sibling search.
    pub fn resolve_from(env: &EnvContext) -> Result<Self, RunError> {
        if let Some(path) = env.get(HELPER_ENV) {
            // The plan requires a trusted absolute path: a relative override
            // would resolve against whatever directory the parent happens to
            // be in, which is not an authority the caller supplied.
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err(RunError::HelperUnavailable);
            }
            return Ok(Self(path));
        }
        let parent = std::env::current_exe().map_err(|_| RunError::HelperUnavailable)?;
        Self::resolve_beside(&parent)
    }

    /// Resolves the helper installed in the parent executable's directory.
    ///
    /// This is the deployment contract: a release or container ships the pair
    /// together, so the parent finds its helper without an environment
    /// override. `parent` is a parameter so the search can be exercised
    /// without installing a binary.
    fn resolve_beside(parent: &Path) -> Result<Self, RunError> {
        let directory = parent.parent().ok_or(RunError::HelperUnavailable)?;
        let candidate = directory.join(HELPER_NAME);
        if candidate.is_file() {
            Ok(Self(candidate))
        } else {
            Err(RunError::HelperUnavailable)
        }
    }

    /// The executable path.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests for helper resolution.

    use std::collections::HashMap;

    use pretty_assertions::assert_eq;

    use super::{HELPER_ENV, HELPER_NAME, HelperProgram};
    use crate::config::EnvContext;

    #[test]
    fn the_environment_override_wins_over_the_sibling_search() {
        // A platform-native absolute path: `/nonexistent` is not absolute on
        // Windows, where the override would then be refused.
        let directory = tempfile::tempdir().expect("temp dir");
        let override_path = directory.path().join(HELPER_NAME);
        let env = EnvContext::for_testing(
            HashMap::from([(HELPER_ENV.to_string(), override_path.display().to_string())]),
            HashMap::new(),
        );
        let program = HelperProgram::resolve_from(&env).expect("the override resolves");
        assert_eq!(program.path(), override_path);
    }

    #[test]
    fn a_relative_override_is_refused() {
        let env = EnvContext::for_testing(
            HashMap::from([(HELPER_ENV.to_string(), "axinite-monty-helper".to_string())]),
            HashMap::new(),
        );
        assert!(
            HelperProgram::resolve_from(&env).is_err(),
            "a relative override is not an authority the caller supplied"
        );
    }

    #[test]
    fn a_helper_beside_the_parent_is_found() {
        let directory = tempfile::tempdir().expect("temp dir");
        let sibling = directory.path().join(HELPER_NAME);
        ambient_fs::write(&sibling, b"#!/bin/sh\n").expect("write helper stand-in");

        let program = HelperProgram::resolve_beside(&directory.path().join("axinite"))
            .expect("the sibling resolves");

        assert_eq!(program.path(), sibling.as_path());
    }

    #[test]
    fn a_missing_sibling_leaves_the_helper_unavailable() {
        let directory = tempfile::tempdir().expect("temp dir");
        assert!(
            HelperProgram::resolve_beside(&directory.path().join("axinite")).is_err(),
            "an installed pair is required; nothing else is searched"
        );
    }
}
