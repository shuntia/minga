//! Minga API client library for Rust.
//!
//! Provides a comprehensive client for the [Minga](https://app.minga.io)
//! educational platform API. Minga uses gRPC-web as its primary communication
//! protocol, with Firebase Authentication for identity management.
//!
//! # Quick start
//!
//! ```rust,no_run
//! use minga::MingaClient;
//!
//! # async fn example() -> Result<(), minga::Error> {
//! let client = MingaClient::new("https://api.us.minga.io");
//!
//! // Authenticate with a Firebase refresh token
//! let fb = client.login_with_refresh_token("your-firebase-refresh-token").await?;
//! println!("Logged in, UID: {}", fb.local_id);
//!
//! // List all mingas (schools/districts)
//! let mingas = client.read_mingas(&[]).await?;
//! for m in &mingas.minga_list {
//!     println!("  {} (type: {})", m.name, m.minga_type);
//! }
//!
//! // Search people
//! let results = client.search_people("John").await?;
//! println!("Found {} people", results.persons.len());
//! # Ok(())
//! # }
//! ```
//!
//! # Authentication flow
//!
//! 1. Sign in via Google Sign-In on the web app to obtain a Firebase refresh token
//! 2. Exchange the refresh token for a Firebase ID token (JWT) using
//!    [`MingaClient::login_with_refresh_token`]
//! 3. The ID token is sent as the `token` header on all gRPC calls
//! 4. `LoginManager/Validate` verifies the token and returns account info
//! 5. Tokens expire after ~1 hour; auto-refresh uses the stored refresh token

pub mod auth;
pub mod client;
pub mod config;
pub mod cookies;
pub mod error;
pub mod pb;
pub mod session;
pub mod transport;

#[cfg(feature = "tui")]
pub mod tui;

pub use auth::FirebaseAuth;
pub use client::MingaClient;
pub use config::MingaConfig;
pub use error::{Error, Result};
pub use pb::*;
