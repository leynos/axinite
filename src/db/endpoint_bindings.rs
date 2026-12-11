//! Database adapters for confidential endpoint bindings.
//!
//! The port lives in the setup feature; these adapters only persist and load
//! ciphertext records. Backend selection happens here so callers never branch
//! on feature flags.

#[cfg(feature = "libsql")]
mod libsql;
#[cfg(all(test, feature = "libsql"))]
mod libsql_tests;
#[cfg(feature = "postgres")]
mod postgres;
#[cfg(all(test, feature = "postgres"))]
mod postgres_tests;

#[cfg(feature = "libsql")]
pub use libsql::LibSqlEndpointBindingRepository;
#[cfg(feature = "postgres")]
pub use postgres::PostgresEndpointBindingRepository;
