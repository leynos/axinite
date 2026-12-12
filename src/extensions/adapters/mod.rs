//! Driven adapters for extension setup ports.
//!
//! The adapters implement the setup-side driven ports: the provider validator
//! (`crate::extensions::setup::SetupProviderValidator`) is implemented here by
//! [`TelegramProviderValidator`], which owns the Telegram field name, HTTP
//! client, and status mapping. The domain keeps only the port in
//! `src/extensions/setup/provider.rs`.

mod telegram_provider;

pub use telegram_provider::TelegramProviderValidator;
