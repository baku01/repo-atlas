//! `atlas-core`: everything Repo Atlas does that does not need a window.
//!
//! * [`url`] – understand pasted GitHub / GitLab addresses
//! * [`provider`], [`github`], [`gitlab`] – read-only access to remote repositories
//! * [`graph`] – commit ordering and lane layout
//! * [`diff`], [`highlight`], [`fuzzy`] – presentation helpers
//! * [`settings`], [`update`] – configuration and self-update from GitHub Releases

pub mod ascii_cinema;
pub mod auth;
pub mod diff;
pub mod error;
pub mod fuzzy;
pub mod github;
pub mod gitlab;
pub mod graph;
pub mod highlight;
pub mod http;
pub mod model;
pub mod provider;
pub mod settings;
pub mod update;
pub mod url;
pub mod util;

pub use error::{Error, Result};
