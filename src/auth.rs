//! Firebase Authentication for Minga.
//!
//! Minga uses Firebase Identity Platform. Users authenticate via Google
//! Sign-In (or email/password for some accounts) which produces a Firebase
//! ID token (JWT). This token is sent as the `token` header on every gRPC
//! call. A refresh token allows obtaining fresh ID tokens without re-login.

use chrono::{DateTime, Duration, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::error::{Error, Result};

/// A Firebase authentication token with expiry tracking.
#[derive(Clone, Debug)]
pub struct FirebaseToken {
    /// Firebase ID token (JWT) used as the `token` header in gRPC calls
    pub id_token: String,
    /// Token used to refresh the ID token when it expires
    pub refresh_token: String,
    /// Firebase user UID
    pub local_id: String,
    /// When this token expires
    pub expires_at: DateTime<Utc>,
}

impl FirebaseToken {
    /// Returns `true` if the token is expired or expires within 60 seconds.
    pub fn is_expired(&self) -> bool {
        Utc::now() >= self.expires_at - Duration::seconds(60)
    }
}

/// Firebase Authentication client.
pub struct FirebaseAuth {
    client: Client,
    api_key: String,
}

impl FirebaseAuth {
    /// Create a new Firebase auth client.
    pub fn new(client: Client, api_key: impl Into<String>) -> Self {
        Self {
            client,
            api_key: api_key.into(),
        }
    }

    /// Exchange a refresh token for a fresh Firebase ID token.
    pub async fn refresh_token(&self, refresh_token: &str) -> Result<FirebaseToken> {
        #[derive(Serialize)]
        struct Req {
            grant_type: String,
            refresh_token: String,
        }

        #[derive(Deserialize)]
        struct Res {
            id_token: String,
            refresh_token: String,
            expires_in: String,
            user_id: String,
            project_id: String,
        }

        let url = format!(
            "https://securetoken.googleapis.com/v1/token?key={}",
            self.api_key
        );

        debug!("refreshing Firebase token");
        let resp = self
            .client
            .post(&url)
            .json(&Req {
                grant_type: "refresh_token".to_string(),
                refresh_token: refresh_token.to_string(),
            })
            .send()
            .await?;

        let http_status = resp.status();
        if !http_status.is_success() {
            let body = resp.text().await?;
            warn!(status = %http_status, "token refresh failed");
            let msg = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(String::from))
                .unwrap_or(body);
            return Err(Error::Auth(format!("Token refresh failed: {}", msg)));
        }

        let data: Res = resp.json().await?;
        let secs: i64 = data.expires_in.parse().unwrap_or(3600);
        info!("Firebase token refreshed, expires in {}s", secs);

        Ok(FirebaseToken {
            id_token: data.id_token,
            refresh_token: data.refresh_token,
            local_id: data.user_id,
            expires_at: Utc::now() + Duration::seconds(secs),
        })
    }
}
