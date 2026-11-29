//! A failing secrets store for setup tests.
//!
//! Delegates every method to an in-memory store except `exists`, which models
//! an unavailable backend. Kept in its own module so `setup_tests` stays
//! within the repository's size budget.

use crate::extensions::setup::binding_test_support::crypto;
use crate::secrets::InMemorySecretsStore;
use crate::testing::credentials::TEST_CRYPTO_KEY;

/// A secrets store whose reads fail, modelling an unavailable backend.
pub(super) struct FailingSecretsStore {
    inner: InMemorySecretsStore,
}

impl FailingSecretsStore {
    pub(super) fn new() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
        }
    }
}

impl crate::secrets::NativeSecretsStore for FailingSecretsStore {
    async fn create(
        &self,
        user_id: &str,
        params: crate::secrets::CreateSecretParams,
    ) -> Result<crate::secrets::Secret, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::create(&self.inner, user_id, params).await
    }

    async fn get(
        &self,
        user_id: &str,
        name: &str,
    ) -> Result<crate::secrets::Secret, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::get(&self.inner, user_id, name).await
    }

    async fn get_decrypted(
        &self,
        user_id: &str,
        name: &str,
    ) -> Result<crate::secrets::DecryptedSecret, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::get_decrypted(&self.inner, user_id, name).await
    }

    async fn exists(
        &self,
        _user_id: &str,
        _name: &str,
    ) -> Result<bool, crate::secrets::SecretError> {
        Err(crate::secrets::SecretError::Database(
            "test backend unavailable".to_string(),
        ))
    }

    async fn list(
        &self,
        user_id: &str,
    ) -> Result<Vec<crate::secrets::SecretRef>, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::list(&self.inner, user_id).await
    }

    async fn delete(&self, user_id: &str, name: &str) -> Result<bool, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::delete(&self.inner, user_id, name).await
    }

    async fn record_usage(&self, secret_id: uuid::Uuid) -> Result<(), crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::record_usage(&self.inner, secret_id).await
    }

    async fn is_accessible(
        &self,
        user_id: &str,
        secret_name: &str,
        allowed_secrets: &[String],
    ) -> Result<bool, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::is_accessible(
            &self.inner,
            user_id,
            secret_name,
            allowed_secrets,
        )
        .await
    }
}
