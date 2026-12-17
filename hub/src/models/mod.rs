//! Satu file per tabel + policy; akses hanya lewat action modul.

pub mod adapter;
pub mod application;
pub mod application_credential;
pub mod audit_event;
pub mod credential;
pub mod field_mapping;
pub mod hub_admin;
pub mod integration;
pub mod integration_endpoint;
pub mod integration_log;
pub mod oauth_authorization_code;
pub mod oauth_refresh_token;
pub mod oauth_user;
pub mod resource_record;
pub mod sync_job;
pub mod sync_job_item;
pub mod value_lookup;
pub mod webhook_delivery;
pub mod webhook_subscription;
