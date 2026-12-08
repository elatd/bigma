//! A careful HTTP client for Figma's official REST API.
//!
//! * Sends the personal access token only to the API host — never to the
//!   pre-signed image URLs Figma hands back for downloads.
//! * Paces every request through the per-tier [`RateLimiter`].
//! * Retries network failures and 5xx with exponential backoff and jitter.
//! * Honors 429 `Retry-After`; waits that are too long to sit through are
//!   surfaced so the run can pause with a clear explanation.
//! * Streams large responses straight to disk while hashing them.

use super::ratelimit::{RateConfig, RateLimiter, Tier};
use futures_util::StreamExt;
use reqwest::header::HeaderMap;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_API_BASE: &str = "https://api.figma.com";
const MAX_TRANSIENT_RETRIES: u32 = 5;
/// Tier-1 calls are the scarce budget; don't burn many on retries.
const MAX_TRANSIENT_RETRIES_T1: u32 = 2;
const MAX_RATE_LIMIT_RETRIES: u32 = 30;
/// Idle time allowed between chunks of a download before we call it stalled.
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, thiserror::Error, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ApiError {
    /// The token is invalid, revoked or expired. The whole run must pause.
    #[error("Figma didn't accept the access token ({message})")]
    Unauthorized { message: String },
    /// The token works but wasn't granted a scope this endpoint needs.
    #[error("The access token is missing a permission ({message})")]
    MissingScope { message: String },
    /// The token can't see this resource (permissions changed, private file…).
    #[error("No access ({message})")]
    Forbidden { message: String },
    #[error("Not found ({message})")]
    NotFound { message: String },
    /// Figma asked us to wait longer than we're willing to sit through, or
    /// the plan/seat only allows a few of these requests per month.
    #[error("Figma's rate limit asks to wait {wait_secs} seconds")]
    RateLimited {
        tier: Tier,
        wait_secs: u64,
        /// Monthly allowance exhausted (Starter-plan file, or View/Collab seat).
        monthly: bool,
        plan_tier: Option<String>,
        limit_type: Option<String>,
        upgrade_link: Option<String>,
    },
    #[error("Figma returned HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("Network problem: {message}")]
    Network { message: String },
    #[error("Figma took too long to respond")]
    Timeout,
    #[error("Stopped")]
    Cancelled,
    #[error("Couldn't write to disk: {message}")]
    Disk { message: String, disk_full: bool },
}

impl ApiError {
    /// Errors that stop the whole run (not just one file). Rate limits are
    /// per plan, so they're handled per file/team rather than stopping everything.
    pub fn is_run_fatal(&self) -> bool {
        matches!(self, ApiError::Unauthorized { .. } | ApiError::Cancelled | ApiError::Disk { disk_full: true, .. })
    }

    pub fn is_transient(&self) -> bool {
        matches!(self, ApiError::Network { .. } | ApiError::Timeout) || matches!(self, ApiError::Http { status, .. } if *status >= 500)
    }

    fn io(e: std::io::Error) -> Self {
        ApiError::Disk { disk_full: crate::util::is_disk_full(&e), message: e.to_string() }
    }
}

/// Things the UI may want to show while the client waits.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ClientEvent {
    RateLimited { tier: Tier, wait_ms: u64 },
    Retrying { attempt: u32, message: String },
}

pub type EventSink = Arc<dyn Fn(ClientEvent) + Send + Sync>;

#[derive(Debug, Default)]
pub struct ApiStats {
    pub requests: [AtomicU64; 3],
    pub rate_limited: AtomicU64,
    pub retries: AtomicU64,
    pub downloads: AtomicU64,
    pub downloaded_bytes: AtomicU64,
}

impl ApiStats {
    pub fn snapshot(&self) -> ApiStatsSnapshot {
        ApiStatsSnapshot {
            tier1: self.requests[0].load(Ordering::Relaxed),
            tier2: self.requests[1].load(Ordering::Relaxed),
            tier3: self.requests[2].load(Ordering::Relaxed),
            rate_limited: self.rate_limited.load(Ordering::Relaxed),
            retries: self.retries.load(Ordering::Relaxed),
            downloads: self.downloads.load(Ordering::Relaxed),
            downloaded_bytes: self.downloaded_bytes.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApiStatsSnapshot {
    pub tier1: u64,
    pub tier2: u64,
    pub tier3: u64,
    pub rate_limited: u64,
    pub retries: u64,
    pub downloads: u64,
    pub downloaded_bytes: u64,
}

/// Result of streaming a response to disk.
#[derive(Debug, Clone)]
pub struct Saved {
    pub bytes: u64,
    pub sha256: String,
    /// First bytes of the body, for format sniffing.
    pub head: Vec<u8>,
    pub content_type: Option<String>,
}

pub struct FigmaClient {
    http: reqwest::Client,
    api_base: String,
    token: String,
    pub limiter: RateLimiter,
    pub stats: ApiStats,
    events: Option<EventSink>,
    /// Longest `Retry-After` we'll sit through before pausing the run.
    pub max_wait: Duration,
}

impl FigmaClient {
    pub fn new(token: impl Into<String>) -> Self {
        Self::with_options(token, DEFAULT_API_BASE, RateConfig::default())
    }

    pub fn with_options(token: impl Into<String>, api_base: &str, rates: RateConfig) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Bigma-Figma-Archiver/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("HTTP client");
        FigmaClient {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            token: token.into(),
            limiter: RateLimiter::new(rates),
            stats: ApiStats::default(),
            events: None,
            max_wait: Duration::from_secs(20 * 60),
        }
    }

    pub fn set_event_sink(&mut self, sink: EventSink) {
        self.events = Some(sink);
    }

    fn emit(&self, e: ClientEvent) {
        if let Some(s) = &self.events {
            s(e);
        }
    }

    /// Send an authenticated GET to the API, with pacing and retries.
    async fn send(
        &self,
        tier: Tier,
        path: &str,
        query: &[(&str, String)],
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<reqwest::Response, ApiError> {
        let url = format!("{}{}", self.api_base, path);
        let mut transient_attempts = 0u32;
        let mut rate_attempts = 0u32;
        loop {
            if !self.limiter.acquire(tier, cancel).await {
                return Err(ApiError::Cancelled);
            }
            self.stats.requests[tier_idx(tier)].fetch_add(1, Ordering::Relaxed);
            let req = self.http.get(&url).query(query).header("X-Figma-Token", &self.token).timeout(timeout);
            let res = tokio::select! {
                r = req.send() => r,
                _ = cancel.cancelled() => return Err(ApiError::Cancelled),
            };
            let err = match res {
                Err(e) => {
                    if e.is_timeout() {
                        ApiError::Timeout
                    } else {
                        ApiError::Network { message: describe_reqwest(&e) }
                    }
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    if resp.status().is_success() {
                        self.limiter.reward(tier);
                        return Ok(resp);
                    }
                    let headers = resp.headers().clone();
                    let body = tokio::select! {
                        b = tokio::time::timeout(Duration::from_secs(30), resp.text()) => b.ok().and_then(|r| r.ok()).unwrap_or_default(),
                        _ = cancel.cancelled() => return Err(ApiError::Cancelled),
                    };
                    let message = error_message(&body, status);
                    if status == 429 {
                        self.stats.rate_limited.fetch_add(1, Ordering::Relaxed);
                        let wait = retry_after(&headers).unwrap_or_else(|| backoff(rate_attempts + 1));
                        rate_attempts += 1;
                        let plan_tier = header_str(&headers, "x-figma-plan-tier");
                        let limit_type = header_str(&headers, "x-figma-rate-limit-type");
                        // Starter-plan files and View/Collab seats get a small
                        // monthly Tier-1 allowance: waiting a minute won't help.
                        let monthly = tier == Tier::T1
                            && (plan_tier.as_deref() == Some("starter") || limit_type.as_deref() == Some("low"));
                        if monthly || wait > self.max_wait || rate_attempts > MAX_RATE_LIMIT_RETRIES {
                            return Err(ApiError::RateLimited {
                                tier,
                                wait_secs: wait.as_secs(),
                                monthly,
                                plan_tier,
                                limit_type,
                                upgrade_link: header_str(&headers, "x-figma-upgrade-link"),
                            });
                        }
                        self.limiter.penalize(tier, wait);
                        self.emit(ClientEvent::RateLimited { tier, wait_ms: wait.as_millis() as u64 });
                        continue;
                    }
                    let e = classify(status, message);
                    if !e.is_transient() {
                        return Err(e);
                    }
                    e
                }
            };
            transient_attempts += 1;
            let max = if tier == Tier::T1 { MAX_TRANSIENT_RETRIES_T1 } else { MAX_TRANSIENT_RETRIES };
            if transient_attempts > max {
                return Err(err);
            }
            self.stats.retries.fetch_add(1, Ordering::Relaxed);
            self.emit(ClientEvent::Retrying { attempt: transient_attempts, message: err.to_string() });
            if !sleep_cancellable(backoff(transient_attempts), cancel).await {
                return Err(ApiError::Cancelled);
            }
        }
    }

    /// GET and parse JSON (for small responses).
    pub async fn get_json(
        &self,
        tier: Tier,
        path: &str,
        query: &[(&str, String)],
        cancel: &CancellationToken,
    ) -> Result<Value, ApiError> {
        let bytes = self.get_bytes(tier, path, query, Duration::from_secs(120), cancel).await?;
        serde_json::from_slice(&bytes).map_err(|e| ApiError::Http { status: 200, message: format!("unreadable JSON from Figma: {e}") })
    }

    /// GET the raw response body (kept byte-for-byte for the archive).
    pub async fn get_bytes(
        &self,
        tier: Tier,
        path: &str,
        query: &[(&str, String)],
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, ApiError> {
        let mut transient = 0;
        loop {
            let resp = self.send(tier, path, query, timeout, cancel).await?;
            let res = tokio::select! {
                b = resp.bytes() => b,
                _ = cancel.cancelled() => return Err(ApiError::Cancelled),
            };
            match res {
                Ok(b) => return Ok(b.to_vec()),
                Err(e) => {
                    transient += 1;
                    if transient > 3 {
                        return Err(if e.is_timeout() { ApiError::Timeout } else { ApiError::Network { message: describe_reqwest(&e) } });
                    }
                    if !sleep_cancellable(backoff(transient), cancel).await {
                        return Err(ApiError::Cancelled);
                    }
                }
            }
        }
    }

    /// GET a (possibly huge) API response and stream it to `dest`.
    pub async fn get_to_file(
        &self,
        tier: Tier,
        path: &str,
        query: &[(&str, String)],
        timeout: Duration,
        dest: &Path,
        cancel: &CancellationToken,
    ) -> Result<Saved, ApiError> {
        let mut transient = 0;
        loop {
            let resp = self.send(tier, path, query, timeout, cancel).await?;
            match stream_to_file(resp, dest, cancel).await {
                Ok(saved) => return Ok(saved),
                Err(e) if e.is_transient() && transient < 3 => {
                    transient += 1;
                    self.stats.retries.fetch_add(1, Ordering::Relaxed);
                    if !sleep_cancellable(backoff(transient), cancel).await {
                        return Err(ApiError::Cancelled);
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Download a pre-signed asset URL (renders, image fills, thumbnails).
    /// The Figma token is deliberately NOT sent here.
    pub async fn download(&self, url: &str, dest: &Path, cancel: &CancellationToken) -> Result<Saved, ApiError> {
        let mut attempt = 0u32;
        loop {
            let res = tokio::select! {
                r = self.http.get(url).timeout(Duration::from_secs(30 * 60)).send() => r,
                _ = cancel.cancelled() => return Err(ApiError::Cancelled),
            };
            let err = match res {
                Err(e) => {
                    if e.is_timeout() {
                        ApiError::Timeout
                    } else {
                        ApiError::Network { message: describe_reqwest(&e) }
                    }
                }
                Ok(resp) if resp.status().is_success() => match stream_to_file(resp, dest, cancel).await {
                    Ok(saved) => {
                        self.stats.downloads.fetch_add(1, Ordering::Relaxed);
                        self.stats.downloaded_bytes.fetch_add(saved.bytes, Ordering::Relaxed);
                        return Ok(saved);
                    }
                    Err(e) => e,
                },
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    // 403/404 from the storage bucket usually means the link expired.
                    let e = match status {
                        403 | 404 | 410 => ApiError::NotFound { message: "the download link expired or is no longer available".into() },
                        429 => ApiError::Http { status, message: "storage asked us to slow down".into() },
                        _ => ApiError::Http { status, message: error_message(&body, status) },
                    };
                    if !(e.is_transient() || status == 429) {
                        return Err(e);
                    }
                    e
                }
            };
            if matches!(err, ApiError::Cancelled | ApiError::Disk { .. }) {
                return Err(err);
            }
            attempt += 1;
            if attempt > 4 {
                return Err(err);
            }
            self.stats.retries.fetch_add(1, Ordering::Relaxed);
            if !sleep_cancellable(backoff(attempt), cancel).await {
                return Err(ApiError::Cancelled);
            }
        }
    }
}

fn tier_idx(t: Tier) -> usize {
    match t {
        Tier::T1 => 0,
        Tier::T2 => 1,
        Tier::T3 => 2,
    }
}

async fn stream_to_file(resp: reqwest::Response, dest: &Path, cancel: &CancellationToken) -> Result<Saved, ApiError> {
    let expected = resp.content_length();
    let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(ApiError::io)?;
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(ApiError::io)?;
    let mut stream = resp.bytes_stream();
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut head = Vec::with_capacity(512);
    let result: Result<(), ApiError> = async {
        loop {
            let next = tokio::select! {
                n = tokio::time::timeout(IDLE_TIMEOUT, stream.next()) => n,
                _ = cancel.cancelled() => return Err(ApiError::Cancelled),
            };
            match next {
                Err(_) => return Err(ApiError::Timeout),
                Ok(None) => return Ok(()),
                Ok(Some(Err(e))) => return Err(ApiError::Network { message: describe_reqwest(&e) }),
                Ok(Some(Ok(chunk))) => {
                    hasher.update(&chunk);
                    if head.len() < 512 {
                        let take = (512 - head.len()).min(chunk.len());
                        head.extend_from_slice(&chunk[..take]);
                    }
                    total += chunk.len() as u64;
                    file.write_all(&chunk).await.map_err(ApiError::io)?;
                }
            }
        }
    }
    .await;
    if let Err(e) = result {
        drop(file);
        let _ = tokio::fs::remove_file(dest).await;
        return Err(e);
    }
    file.flush().await.map_err(ApiError::io)?;
    file.sync_all().await.map_err(ApiError::io)?;
    drop(file);
    if let Some(exp) = expected {
        if exp != total {
            let _ = tokio::fs::remove_file(dest).await;
            return Err(ApiError::Network { message: format!("download ended early ({total} of {exp} bytes)") });
        }
    }
    if total == 0 {
        let _ = tokio::fs::remove_file(dest).await;
        return Err(ApiError::Network { message: "Figma sent an empty file".into() });
    }
    Ok(Saved { bytes: total, sha256: hex::encode(hasher.finalize()), head, content_type })
}

fn classify(status: u16, message: String) -> ApiError {
    let lower = message.to_ascii_lowercase();
    match status {
        401 => ApiError::Unauthorized { message },
        403 if lower.contains("scope") => ApiError::MissingScope { message },
        403 if lower.contains("token") || lower.contains("expired") || lower.contains("unauthori") => ApiError::Unauthorized { message },
        403 => ApiError::Forbidden { message },
        404 => ApiError::NotFound { message },
        _ => ApiError::Http { status, message },
    }
}

/// Pull a human message out of Figma's error JSON (`{"status":403,"err":"…"}`
/// or `{"error":true,"message":"…"}`), falling back to the raw body.
pub fn error_message(body: &str, status: u16) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for k in ["err", "message", "error"] {
            if let Some(s) = v.get(k).and_then(Value::as_str) {
                if !s.is_empty() {
                    return s.to_string();
                }
            }
        }
    }
    let trimmed: String = body.trim().chars().take(200).collect();
    if trimmed.is_empty() {
        format!("HTTP {status}")
    } else {
        trimmed
    }
}

fn header_str(h: &HeaderMap, name: &str) -> Option<String> {
    h.get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
}

fn retry_after(h: &HeaderMap) -> Option<Duration> {
    let v = h.get("retry-after")?.to_str().ok()?.trim().to_string();
    if let Ok(secs) = v.parse::<f64>() {
        return Some(Duration::from_secs_f64(secs.max(1.0)));
    }
    let when = chrono::DateTime::parse_from_rfc2822(&v).ok()?;
    let secs = (when.timestamp() - chrono::Utc::now().timestamp()).max(1);
    Some(Duration::from_secs(secs as u64))
}

/// 2s, 4s, 8s … capped at 2 minutes, with ±25% jitter.
fn backoff(attempt: u32) -> Duration {
    let base = 2f64.powi(attempt.min(7) as i32).min(120.0);
    let jitter = 0.75 + fastrand::f64() * 0.5;
    Duration::from_secs_f64(base * jitter)
}

async fn sleep_cancellable(d: Duration, cancel: &CancellationToken) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(d) => true,
        _ = cancel.cancelled() => false,
    }
}

fn describe_reqwest(e: &reqwest::Error) -> String {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_errors() {
        assert!(matches!(classify(403, "Invalid token".into()), ApiError::Unauthorized { .. }));
        assert!(matches!(classify(403, "Invalid scope(s): file_versions:read".into()), ApiError::MissingScope { .. }));
        assert!(matches!(classify(403, "Forbidden".into()), ApiError::Forbidden { .. }));
        assert!(matches!(classify(404, "Not found".into()), ApiError::NotFound { .. }));
        assert!(classify(502, "Bad gateway".into()).is_transient());
        assert!(!classify(400, "Render timeout".into()).is_transient());
    }

    #[test]
    fn reads_error_bodies() {
        assert_eq!(error_message(r#"{"status":403,"err":"Invalid token"}"#, 403), "Invalid token");
        assert_eq!(error_message(r#"{"error":true,"status":404,"message":"Not found"}"#, 404), "Not found");
        assert_eq!(error_message("", 500), "HTTP 500");
    }

    #[test]
    fn parses_retry_after() {
        let mut h = HeaderMap::new();
        h.insert("retry-after", "42".parse().unwrap());
        assert_eq!(retry_after(&h), Some(Duration::from_secs(42)));
        let mut h2 = HeaderMap::new();
        h2.insert("retry-after", "0".parse().unwrap());
        assert_eq!(retry_after(&h2), Some(Duration::from_secs(1)));
    }
}
