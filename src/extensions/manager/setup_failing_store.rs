//! A failing secrets store for setup tests.
//!
//! Delegates every method to an in-memory store except `exists`, which models
//! an unavailable backend. Kept in its own module so `setup_tests` stays
//! within the repository's size budget.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::extensions::setup::binding_test_support::crypto;
use crate::secrets::InMemorySecretsStore;
use crate::testing::credentials::TEST_CRYPTO_KEY;

/// A secrets store with injectable read or delete failures.
pub(super) struct FailingSecretsStore {
    inner: InMemorySecretsStore,
    fail_reads: bool,
    fail_deletes: bool,
    fail_deletes_once: AtomicBool,
}

impl FailingSecretsStore {
    /// A store whose `exists` reads fail.
    pub(super) fn new() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: true,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
        }
    }

    /// A store whose deletes fail, modelling an unavailable grant cleanup.
    pub(super) fn failing_deletes() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_deletes: true,
            fail_deletes_once: AtomicBool::new(false),
        }
    }

    /// A store whose first delete fails and later deletes succeed.
    pub(super) fn failing_deletes_once() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(true),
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

    async fn create_if_absent(
        &self,
        user_id: &str,
        params: crate::secrets::CreateSecretParams,
    ) -> Result<Option<crate::secrets::Secret>, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::create_if_absent(&self.inner, user_id, params).await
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

    async fn exists(&self, user_id: &str, name: &str) -> Result<bool, crate::secrets::SecretError> {
        if self.fail_reads {
            return Err(crate::secrets::SecretError::Database(
                "test backend unavailable".to_string(),
            ));
        }
        crate::secrets::NativeSecretsStore::exists(&self.inner, user_id, name).await
    }

    async fn list(
        &self,
        user_id: &str,
    ) -> Result<Vec<crate::secrets::SecretRef>, crate::secrets::SecretError> {
        crate::secrets::NativeSecretsStore::list(&self.inner, user_id).await
    }

    async fn delete(&self, user_id: &str, name: &str) -> Result<bool, crate::secrets::SecretError> {
        if self.fail_deletes || self.fail_deletes_once.swap(false, Ordering::SeqCst) {
            return Err(crate::secrets::SecretError::Database(
                "test backend unavailable".to_string(),
            ));
        }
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
