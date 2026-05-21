//! Persistent session state saved to /tmp/minga_session.json.
//!
//! Stores the Firebase refresh + ID token, user info, and minga info so
//! the TUI and CLI can resume without re-entering credentials.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DEFAULT_PATH: &str = "/tmp/minga_session.json";

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Session {
    pub refresh_token: String,
    pub id_token: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub person_hash: String,
    pub person_name: String,
    pub minga_hash: String,
    pub minga_name: String,
    pub api_url: String,
}

impl Session {
    pub fn default_path() -> PathBuf {
        PathBuf::from(DEFAULT_PATH)
    }

    pub fn load() -> Option<Self> {
        Self::load_from(Self::default_path())
    }

    pub fn load_from(path: impl AsRef<Path>) -> Option<Self> {
        let data = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&data).ok()
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(Self::default_path())
    }

    pub fn save_to(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(path, data)
    }

    /// True if the stored ID token is still valid (with 60-second buffer).
    pub fn id_token_valid(&self) -> bool {
        if self.id_token.is_empty() {
            return false;
        }
        match self.expires_at {
            Some(exp) => Utc::now() < exp - chrono::Duration::seconds(60),
            None => false,
        }
    }

    pub fn has_refresh_token(&self) -> bool {
        !self.refresh_token.is_empty()
    }
}
