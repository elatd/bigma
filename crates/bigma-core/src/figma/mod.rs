//! Figma REST API access: client (auth, retries, streaming), per-tier rate
//! limiting, and typed endpoint wrappers. Only documented endpoints are used.

pub mod api;
pub mod client;
pub mod ratelimit;

pub use client::{ApiError, ApiStatsSnapshot, ClientEvent, EventSink, FigmaClient, Saved, DEFAULT_API_BASE};
pub use ratelimit::{RateConfig, RateLimiter, Tier};
