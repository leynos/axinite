//! Planning of setup submissions against a declaration snapshot.

use crate::extensions::ExtensionError;
use crate::extensions::setup::{SetupOperation, SetupPlan};

use super::ExtensionManager;
use super::setup_schema::setup_rejection;

impl ExtensionManager {
    /// Build the setup snapshot and then plan the operations against it.
    ///
    /// # Parameters
    ///
    /// - `name` is the installed extension receiving the submission.
    /// - `operations` is the submitted secret and endpoint operations.
    ///
    /// # Returns
    ///
    /// The ordered plan the caller executes.
    ///
    /// # Errors
    ///
    /// A snapshot read failure or a planner rejection is returned before any
    /// write.
    pub async fn plan_submission(
        &self,
        name: &str,
        operations: Vec<SetupOperation>,
    ) -> Result<SetupPlan, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        crate::extensions::setup::plan_setup(snapshot.declarations(), operations)
            .map_err(setup_rejection)
    }
}
