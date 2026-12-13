//! A failing secrets store for setup tests.
//!
//! Delegates every method to an in-memory store except `exists`, which models
//! an unavailable backend. Kept in its own module so `setup_tests` stays
//! within the repository's size budget.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::extensions::setup::binding_test_support::crypto;
use crate::secrets::InMemorySecretsStore;
use crate::testing::credentials::TEST_CRYPTO_KEY;

/// A secrets store with injectable read or delete failures.
pub(crate) struct FailingSecretsStore {
    inner: InMemorySecretsStore,
    fail_reads: bool,
    fail_reads_after_write: AtomicBool,
    /// Fail `exists` while `get` keeps working, to model a marker-store fault.
    fail_exists: bool,
    /// Fail `exists` only after this many successful calls.
    fail_exists_after: Option<usize>,
    /// Number of `exists` calls observed.
    exists_calls: AtomicUsize,
    reads_lost: AtomicBool,
    fail_creates: bool,
    /// Fail `create_if_absent`, modelling an unavailable obligation marker.
    fail_marker_creates: bool,
    fail_deletes: bool,
    fail_deletes_once: AtomicBool,
    fail_marker_deletes: bool,
    delete_attempts: AtomicUsize,
    create_attempts: AtomicUsize,
}

impl FailingSecretsStore {
    /// A store whose `exists` reads fail.
    pub(crate) fn new() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: true,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose marker reads fail while credential values stay readable.
    ///
    /// This isolates a readiness recomputation failure from a snapshot failure:
    /// declarations load through `get`, but the OAuth purge-marker check needs
    /// `exists`.
    #[cfg(all(feature = "libsql", feature = "test-helpers"))]
    pub(crate) fn failing_exists() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: true,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose `exists` fails only after `successes` successful calls.
    ///
    /// This lets the pre-authorization marker reconciliation succeed and the
    /// later authentication marker read fail.
    #[cfg(all(feature = "libsql", feature = "test-helpers"))]
    pub(crate) fn failing_exists_after(successes: usize) -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: Some(successes),
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose reads start failing after the first plain `create`.
    pub(crate) fn failing_reads_after_write() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(true),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose conditional marker write fails, modelling a store that
    /// cannot record a purge obligation.
    pub(crate) fn failing_marker_creates() -> Self {
        Self {
            fail_marker_creates: true,
            ..Self::new()
        }
    }

    /// A store whose plain `create` fails, modelling a refused credential
    /// write while conditional marker writes still succeed.
    #[cfg(feature = "metrics")]
    pub(crate) fn failing_creates() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: true,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose deletes fail, modelling an unavailable grant cleanup.
    pub(crate) fn failing_deletes() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: true,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose credential writes and deletes both fail.
    pub(crate) fn failing_writes_and_deletes() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: true,
            fail_marker_creates: false,
            fail_deletes: true,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose OAuth purge-marker delete fails but grant deletes work.
    pub(crate) fn failing_marker_deletes() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(false),
            fail_marker_deletes: true,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// A store whose first delete fails and later deletes succeed.
    pub(crate) fn failing_deletes_once() -> Self {
        let crypto = crypto(TEST_CRYPTO_KEY);
        Self {
            inner: InMemorySecretsStore::new(crypto),
            fail_reads: false,
            fail_reads_after_write: AtomicBool::new(false),
            fail_exists: false,
            fail_exists_after: None,
            exists_calls: AtomicUsize::new(0),
            reads_lost: AtomicBool::new(false),
            fail_creates: false,
            fail_marker_creates: false,
            fail_deletes: false,
            fail_deletes_once: AtomicBool::new(true),
            fail_marker_deletes: false,
            delete_attempts: AtomicUsize::new(0),
            create_attempts: AtomicUsize::new(0),
        }
    }

    /// How many delete calls the store received.
    pub(crate) fn delete_attempts(&self) -> usize {
        self.delete_attempts.load(Ordering::SeqCst)
    }

    /// How many `create` and `create_if_absent` calls the store received.
    pub(crate) fn create_attempts(&self) -> usize {
        self.create_attempts.load(Ordering::SeqCst)
    }

    /// Whether the `exists` call with this ordinal should fail.
    fn exists_should_fail(&self, call: usize) -> bool {
        let after_limit = self
            .fail_exists_after
            .is_some_and(|successes| call > successes);
        [self.reads_failing(), self.fail_exists, after_limit]
            .into_iter()
            .any(|fails| fails)
    }

    /// Whether reads should currently fail.
    fn reads_failing(&self) -> bool {
        self.fail_reads || self.reads_lost.load(Ordering::SeqCst)
    }

    /// Whether this delete should be refused, consuming the once-only flag.
    fn should_fail_delete(&self, name: &str) -> bool {
        if self.fail_deletes {
            return true;
        }
        if self.fail_deletes_once.swap(false, Ordering::SeqCst) {
            return true;
        }
        self.fail_marker_deletes && name.ends_with("_oauth_purge_pending")
    }
}

impl crate::secrets::NativeSecretsStore for FailingSecretsStore {
    async fn create(
        &self,
        user_id: &str,
        params: crate::secrets::CreateSecretParams,
    ) -> Result<crate::secrets::Secret, crate::secrets::SecretError> {
        self.create_attempts.fetch_add(1, Ordering::SeqCst);
        if self.fail_creates {
            return Err(crate::secrets::SecretError::Database(
                "test backend unavailable".to_string(),
            ));
        }
        let created =
            crate::secrets::NativeSecretsStore::create(&self.inner, user_id, params).await?;
        if self.fail_reads_after_write.load(Ordering::SeqCst) {
            self.reads_lost.store(true, Ordering::SeqCst);
        }
        Ok(created)
    }

    async fn create_if_absent(
        &self,
        user_id: &str,
        params: crate::secrets::CreateSecretParams,
    ) -> Result<Option<crate::secrets::Secret>, crate::secrets::SecretError> {
        self.create_attempts.fetch_add(1, Ordering::SeqCst);
        if self.fail_marker_creates {
            return Err(crate::secrets::SecretError::Database(
                "test marker store unavailable".to_string(),
            ));
        }
        crate::secrets::NativeSecretsStore::create_if_absent(&self.inner, user_id, params).await
    }

    async fn get(
        &self,
        user_id: &str,
        name: &str,
    ) -> Result<crate::secrets::Secret, crate::secrets::SecretError> {
        if self.reads_failing() {
            return Err(crate::secrets::SecretError::Database(
                "test backend unavailable".to_string(),
            ));
        }
        crate::secrets::NativeSecretsStore::get(&self.inner, user_id, name).await
    }

    async fn get_decrypted(
        &self,
        user_id: &str,
        name: &str,
    ) -> Result<crate::secrets::DecryptedSecret, crate::secrets::SecretError> {
        if self.reads_failing() {
            return Err(crate::secrets::SecretError::Database(
                "test backend unavailable".to_string(),
            ));
        }
        crate::secrets::NativeSecretsStore::get_decrypted(&self.inner, user_id, name).await
    }

    async fn exists(&self, user_id: &str, name: &str) -> Result<bool, crate::secrets::SecretError> {
        let call = self.exists_calls.fetch_add(1, Ordering::SeqCst) + 1;
        if self.exists_should_fail(call) {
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
        self.delete_attempts.fetch_add(1, Ordering::SeqCst);
        if self.should_fail_delete(name) {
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
