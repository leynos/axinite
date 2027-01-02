//! Conditional-create contract shared by the persistent secret stores.
//!
//! The in-memory cases live in `tests.rs`; these run the same three rules
//! against real libSQL and PostgreSQL schemas, where the conditional insert is
//! a single SQL statement rather than a lock-protected check.

use std::sync::Arc;

use secrecy::SecretString;

use crate::secrets::{CreateSecretParams, NativeSecretsStore, SecretsCrypto};
use crate::testing::credentials::TEST_CRYPTO_KEY;

fn crypto() -> Arc<SecretsCrypto> {
    Arc::new(SecretsCrypto::new(SecretString::from(TEST_CRYPTO_KEY)).expect("test key"))
}

/// Assert the three conditional-create rules against one store.
async fn assert_conditional_create<S: NativeSecretsStore>(store: &S, user: &str) {
    // An existing live value is kept.
    NativeSecretsStore::create(
        store,
        user,
        CreateSecretParams::new("existing", "kept-value"),
    )
    .await
    .expect("seed the existing value");
    let kept = NativeSecretsStore::create_if_absent(
        store,
        user,
        CreateSecretParams::new("existing", "replacement"),
    )
    .await
    .expect("conditional create");
    assert!(kept.is_none(), "a live row must not be replaced");
    let stored = NativeSecretsStore::get_decrypted(store, user, "existing")
        .await
        .expect("read the existing value");
    assert_eq!(stored.expose(), "kept-value");

    // A missing value is created.
    let created = NativeSecretsStore::create_if_absent(
        store,
        user,
        CreateSecretParams::new("missing", "fresh-value"),
    )
    .await
    .expect("conditional create");
    assert!(created.is_some(), "a missing row must be created");

    // An expired value is replaced.
    let past = chrono::Utc::now() - chrono::Duration::seconds(60);
    NativeSecretsStore::create(
        store,
        user,
        CreateSecretParams::new("expired", "expired-value").with_expiry(past),
    )
    .await
    .expect("seed the expired value");
    let replaced = NativeSecretsStore::create_if_absent(
        store,
        user,
        CreateSecretParams::new("expired", "new-value"),
    )
    .await
    .expect("conditional create");
    assert!(replaced.is_some(), "an expired row must be replaced");
    let stored = NativeSecretsStore::get_decrypted(store, user, "expired")
        .await
        .expect("read the replacement");
    assert_eq!(stored.expose(), "new-value");
}

#[cfg(feature = "libsql")]
#[tokio::test]
async fn libsql_create_if_absent_follows_the_live_row_rule() {
    let backend = crate::db::libsql::LibSqlBackend::new_memory()
        .await
        .expect("libsql backend");
    crate::db::NativeDatabase::run_migrations(&backend)
        .await
        .expect("migrations");
    let store = crate::secrets::LibSqlSecretsStore::new(backend.shared_db(), crypto());

    assert_conditional_create(&store, "user").await;
}

#[cfg(feature = "postgres")]
#[tokio::test]
async fn postgres_create_if_absent_follows_the_live_row_rule() {
    let Some(database) = crate::testing::postgres::try_test_pg_db()
        .await
        .expect("Postgres test harness")
    else {
        return;
    };
    crate::db::NativeDatabase::run_migrations(&*database)
        .await
        .expect("migrations");
    let store = crate::secrets::PostgresSecretsStore::new(database.pool(), crypto());

    assert_conditional_create(&store, "user").await;
}
