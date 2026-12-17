//! Adapter SPI, registry, generic_rest, dan adapter custom (Bagian F).

use std::sync::Arc;

pub mod adapter;
pub mod custom;
pub mod generic_rest;
pub mod registry;

pub use adapter::{
    AdapterContext, AdapterError, AdapterOutput, CanonicalRecord, ConnectionStage, ConnectionTest,
    Cursor, IntegrationAdapter, PushResult, RawRecord, SecretBag, StageResult,
};
pub use custom::{SiAsnAdapter, SimAsnAdapter, TteAdapter};
pub use generic_rest::GenericRestAdapter;
pub use registry::{AdapterRegistry, RegistryError};

/// Bangun `AdapterRegistry` bawaan saat boot aplikasi.
#[must_use]
pub fn default_registry() -> AdapterRegistry {
    let mut registry = AdapterRegistry::new();
    registry
        .register(Arc::new(GenericRestAdapter::new()))
        .expect("generic_rest adapter unik");
    registry
        .register(Arc::new(SimAsnAdapter::new()))
        .expect("sim_asn adapter unik");
    registry
        .register(Arc::new(SiAsnAdapter::new()))
        .expect("si_asn adapter unik");
    registry
        .register(Arc::new(TteAdapter::new()))
        .expect("tte adapter unik");
    registry
}
