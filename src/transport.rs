//! gRPC-web transport layer for the Minga API.
//!
//! Minga uses the gRPC-web protocol with the following framing:
//! - Content-Type: `application/grpc-web+proto`
//! - x-grpc-web: `1`
//! - Request body: `[0x00 flag][4 byte big-endian length][protobuf bytes]`
//! - Response body: one or more frames. Data frames have flag `0x00`,
//!   trailer frames have flag `0x80` and contain gRPC status.

use std::path::Path;
use std::time::Duration;

use reqwest::Client;
use tracing::debug;

use crate::error::{Error, Result};

const GRPC_CONTENT_TYPE: &str = "application/grpc-web+proto";
const GRPC_WEB_VERSION: &str = "1";

/// Low-level gRPC-web transport. Handles framing, cookie injection, and
/// response parsing (data frames + trailer status).
pub struct GrpcWebTransport {
    client: Client,
    base_url: String,
}

impl GrpcWebTransport {
    /// Create a new transport pointing at a gRPC-web gateway.
    pub fn new(base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .cookie_store(true)
            .build()
            .expect("Failed to create HTTP client");

        Self {
            client,
            base_url: base_url.into(),
        }
    }

    /// Create a transport that sends Cloudflare cookies on every request.
    pub fn with_cookies(base_url: impl Into<String>, cookie_path: impl AsRef<Path>) -> Self {
        let cookie_header = crate::cookies::load_cookie_header(cookie_path);
        let mut builder = Client::builder()
            .timeout(Duration::from_secs(30))
            .cookie_store(true);
        if let Some(ref cookie_val) = cookie_header {
            builder = builder.default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert(
                    reqwest::header::COOKIE,
                    reqwest::header::HeaderValue::from_str(cookie_val).unwrap(),
                );
                h
            });
        }
        let client = builder.build().expect("Failed to create HTTP client");

        Self {
            client,
            base_url: base_url.into(),
        }
    }

    /// Access the underlying `reqwest::Client`.
    pub fn get_client(&self) -> &Client {
        &self.client
    }

    /// Construct a transport from an existing `reqwest::Client`.
    pub fn from_client(client: Client, base_url: impl Into<String>) -> Self {
        Self {
            client,
            base_url: base_url.into(),
        }
    }

    // ── framing ──────────────────────────────────────────────────────────

    /// Frame a protobuf payload for gRPC-web:
    /// `[0x00 (data flag)][4-byte big-endian payload length][payload]`
    fn frame_request(payload: &[u8]) -> Vec<u8> {
        let len = payload.len() as u32;
        let mut framed = Vec::with_capacity(5 + payload.len());
        framed.push(0x00);
        framed.extend_from_slice(&len.to_be_bytes());
        framed.extend_from_slice(payload);
        framed
    }

    /// Parse a gRPC-web response body into the decoded protobuf message bytes.
    /// Handles both data frames (flag 0x00) and trailer frames (flag 0x80).
    fn parse_response(data: &[u8]) -> Result<Vec<u8>> {
        if data.is_empty() {
            return Err(Error::InvalidFrame);
        }

        let mut pos = 0;
        let mut message_data: Option<Vec<u8>> = None;

        while pos < data.len() {
            if pos + 5 > data.len() {
                return Err(Error::InvalidFrame);
            }

            let flag = data[pos];
            let len = u32::from_be_bytes([
                data[pos + 1],
                data[pos + 2],
                data[pos + 3],
                data[pos + 4],
            ]) as usize;

            pos += 5;

            if pos + len > data.len() {
                return Err(Error::InvalidFrame);
            }

            let payload = &data[pos..pos + len];
            pos += len;

            if flag == 0x00 {
                message_data = Some(payload.to_vec());
            } else if flag == 0x80 {
                let mut grpc_status: Option<u32> = None;
                let mut grpc_message: Option<String> = None;
                let mut i = 0;
                while i < payload.len() {
                    let colon = payload[i..]
                        .iter()
                        .position(|&b| b == b':')
                        .map(|p| i + p);

                    match colon {
                        Some(c) => {
                            let key = std::str::from_utf8(&payload[i..c])
                                .unwrap_or("")
                                .trim()
                                .to_lowercase();
                            let val_start = c + 1;
                            let val_end = payload[val_start..]
                                .iter()
                                .position(|&b| b == b'\n')
                                .map(|p| val_start + p)
                                .unwrap_or(payload.len());
                            let value = std::str::from_utf8(&payload[val_start..val_end])
                                .unwrap_or("")
                                .trim()
                                .to_string();

                            match key.as_str() {
                                "grpc-status" => grpc_status = value.parse::<u32>().ok(),
                                "grpc-message" => grpc_message = Some(value),
                                _ => {}
                            }

                            i = if val_end < payload.len() {
                                val_end + 1
                            } else {
                                payload.len()
                            };
                        }
                        None => break,
                    }
                }

                if let Some(status) = grpc_status {
                    if status != 0 {
                        return Err(Error::Grpc {
                            status,
                            message: grpc_message.unwrap_or_default(),
                        });
                    }
                }
            }
        }

        message_data.ok_or(Error::InvalidFrame)
    }

    // ── public API ───────────────────────────────────────────────────────

    /// Perform a unary gRPC-web call.
    ///
    /// * `service` / `method` – used to build the URL: `{base_url}/{service}/{method}`
    /// * `request_payload` – serialized protobuf request bytes
    /// * `auth_token` – optional bearer-style token sent as the `token` header
    pub async fn unary_call(
        &self,
        service: &str,
        method: &str,
        request_payload: &[u8],
        auth_token: Option<&str>,
    ) -> Result<Vec<u8>> {
        let url = format!("{}/{}/{}", self.base_url, service, method);
        let framed = Self::frame_request(request_payload);
        debug!(%url, req_len = request_payload.len(), "transport request");

        let mut req = self
            .client
            .post(&url)
            .header("content-type", GRPC_CONTENT_TYPE)
            .header("x-grpc-web", GRPC_WEB_VERSION)
            .body(framed);

        if let Some(token) = auth_token {
            req = req.header("token", token);
        }

        let resp = req.send().await?;
        let status = resp.status();
        debug!(%url, http_status = %status, "transport response");

        // Check header-based gRPC status first (Envoy/grpc-web proxy may
        // set grpc-status as an HTTP header with no body).
        let grpc_status = resp
            .headers()
            .get("grpc-status")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok());
        let grpc_message = resp
            .headers()
            .get("grpc-message")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        if status != reqwest::StatusCode::OK {
            let body = resp.text().await?;
            return Err(Error::Grpc {
                status: status.as_u16() as u32,
                message: body,
            });
        }

        // Non-zero header-based gRPC status means proxy-level error.
        if let Some(s) = grpc_status {
            if s != 0 {
                return Err(Error::Grpc {
                    status: s,
                    message: grpc_message,
                });
            }
        }

        let bytes = resp.bytes().await?;
        Self::parse_response(&bytes)
    }
}
