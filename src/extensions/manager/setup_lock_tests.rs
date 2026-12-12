//! Setup and removal serialize on the per-extension lock.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use super::setup_fixture::{TOOL_MANIFEST, build_fixture, build_fixture_with, secret_op};
use crate::extensions::setup::binding_test_support::crypto;
use crate::secrets::InMemorySecretsStore;
use crate::testing::credentials::TEST_CRYPTO_KEY;

/// A secrets store whose first plain `create` waits for a release signal.
struct GatedStore {
    inner: InMemorySecretsStore,
    entered: Arc<Semaphore>,
    release: Arc<Semaphore>,
}

impl GatedStore {
    fn new(entered: Arc<Semaphore>, release: Arc<Semaphore>) -> Self {
        Self {
            inner: InMemorySecretsStore::new(crypto(TEST_CRYPTO_KEY)),
            entered,
            release,
        }
    }
}

impl crate::secrets::NativeSecretsStore for GatedStore {
    async fn create(
        &self,
        user_id: &str,
        params: crate::secrets::CreateSecretParams,
    ) -> Result<crate::secrets::Secret, crate::secrets::SecretError> {
        self.entered.add_permits(1);
        let _permit = self.release.acquire().await.expect("gate open");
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
        crate::secrets::NativeSecretsStore::exists(&self.inner, user_id, name).await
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

/// Removal waits for an in-flight submission to release the lock.
#[tokio::test]
async fn removal_waits_for_an_in_flight_submission() {
    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let store = Arc::new(GatedStore::new(Arc::clone(&entered), Arc::clone(&release)));
    let fixture = build_fixture_with("jmap", TOOL_MANIFEST, Some(store));
    let manager = Arc::new(fixture.manager);

    let apply_manager = Arc::clone(&manager);
    let apply = tokio::spawn(async move {
        apply_manager
            .apply_setup("jmap", vec![secret_op("token", "s3cret")])
            .await
    });
    entered.acquire().await.expect("write started").forget();

    let remove_manager = Arc::clone(&manager);
    let remove = tokio::spawn(async move { remove_manager.remove("jmap").await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !remove.is_finished(),
        "removal must wait while the submission holds the lock"
    );

    release.add_permits(1);
    apply
        .await
        .expect("apply task")
        .expect("submission applies");
    remove
        .await
        .expect("remove task")
        .expect("removal succeeds");
}

/// External authentication waits for an in-flight setup submission.
#[tokio::test]
async fn authentication_waits_for_the_setup_lock() {
    let fixture = build_fixture("jmap", TOOL_MANIFEST);
    let manager = Arc::new(fixture.manager);
    let lock = manager.setup_lock("jmap").await;
    let guard = lock.lock().await;

    let auth_manager = Arc::clone(&manager);
    let auth = tokio::spawn(async move { auth_manager.auth("jmap", None).await });

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !auth.is_finished(),
        "authentication must wait while setup holds the lock"
    );

    drop(guard);
    auth.await
        .expect("auth task")
        .expect("authentication completes after the lock");
}

/// A differently cased name resolves to the same lock and identity.
#[tokio::test]
async fn differently_cased_authentication_shares_the_setup_lock() {
    let fixture = build_fixture("jmap", TOOL_MANIFEST);
    let manager = Arc::new(fixture.manager);
    let lock = manager.setup_lock("jmap").await;
    let guard = lock.lock().await;

    let auth_manager = Arc::clone(&manager);
    let auth = tokio::spawn(async move { auth_manager.auth("JMAP", None).await });

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !auth.is_finished(),
        "a cased alias must wait on the canonical extension's lock"
    );

    drop(guard);
    auth.await
        .expect("auth task")
        .expect("authentication completes after the lock");
}

/// Both entry points wait on the same lock when it is already held.
#[tokio::test]
async fn submission_and_removal_share_the_lock() {
    let fixture = build_fixture("jmap", TOOL_MANIFEST);
    let manager = Arc::new(fixture.manager);
    let lock = manager.setup_lock("jmap").await;
    let guard = lock.lock().await;

    let apply_manager = Arc::clone(&manager);
    let apply = tokio::spawn(async move {
        apply_manager
            .apply_setup("jmap", vec![secret_op("token", "s3cret")])
            .await
    });
    let remove_manager = Arc::clone(&manager);
    let remove = tokio::spawn(async move { remove_manager.remove("jmap").await });

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!apply.is_finished(), "submission waits for the lock");
    assert!(!remove.is_finished(), "removal waits for the lock");

    drop(guard);
    apply
        .await
        .expect("apply task")
        .expect("submission applies");
    remove
        .await
        .expect("remove task")
        .expect("removal succeeds");
}
