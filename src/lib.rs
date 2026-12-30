//! Online platform API for Sonic 4 Recompiled. See `docs/online-platform/ARCHITECTURE.md`.
//!
//! routes (HTTP) -> services (rules) -> repositories (queries) -> entities (tables).

pub mod config;
pub mod database;
pub mod entities;
pub mod errors;
pub mod mail;
pub mod middleware;
pub mod repositories;
pub mod routes;
pub mod security;
pub mod services;
pub mod state;
pub mod storage;
pub mod telemetry;
