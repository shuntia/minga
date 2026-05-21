/// Configuration for connecting to the Minga API.
#[derive(Clone, Debug)]
pub struct MingaConfig {
    /// gRPC-web gateway URL (e.g. `https://api.minga.io`)
    pub api_url: String,

    /// Optional path to a Netscape-format cookies file (for Cloudflare bypass)
    pub cookie_path: Option<String>,

    /// Firebase API key (defaults to the production key from app.minga.io)
    pub firebase_api_key: String,

    /// Firebase auth domain
    pub firebase_auth_domain: String,

    /// Request timeout in seconds
    pub timeout_secs: u64,
}

impl Default for MingaConfig {
    fn default() -> Self {
        Self {
            api_url: "https://api.us.minga.io".into(),
            cookie_path: None,
            firebase_api_key: "AIzaSyCQqKlvDCuwg3JpH9rirZBcFsC608vp1qg".into(),
            firebase_auth_domain: "auth.minga.io".into(),
            timeout_secs: 30,
        }
    }
}

impl MingaConfig {
    pub fn new(api_url: impl Into<String>) -> Self {
        Self {
            api_url: api_url.into(),
            ..Default::default()
        }
    }

    pub fn with_cookies(mut self, path: impl Into<String>) -> Self {
        self.cookie_path = Some(path.into());
        self
    }
}
