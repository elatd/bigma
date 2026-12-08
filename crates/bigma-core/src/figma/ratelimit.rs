//! Per-tier pacing for Figma's REST API.
//!
//! Figma groups endpoints into rate-limit tiers and meters them per user. We
//! pace each tier independently (a GCRA / virtual-scheduling token bucket), and
//! when Figma still answers 429 we honor `Retry-After` for that tier and slow
//! the tier down a little so we don't keep bumping into the ceiling.

use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Tier {
    T1,
    T2,
    T3,
}

impl Tier {
    fn idx(self) -> usize {
        match self {
            Tier::T1 => 0,
            Tier::T2 => 1,
            Tier::T3 => 2,
        }
    }
}

/// Requests per minute we start at in each tier, the most we'll probe up to,
/// and how many may go at once.
#[derive(Debug, Clone, Copy)]
pub struct RateConfig {
    pub per_minute: [f64; 3],
    pub ceiling: [f64; 3],
    pub burst: [u32; 3],
}

impl Default for RateConfig {
    fn default() -> Self {
        // Figma's published limits for Full/Dev seats (since 2025-11-17):
        //   Tier 1: 10/min Professional, 15/min Organization, 20/min Enterprise
        //   Tier 2: 25 / 50 / 100 per minute,  Tier 3: 50 / 100 / 150 per minute
        // Start at the Professional rate (safe on every paid plan) and probe
        // gently upward; a 429 teaches us where the real ceiling is.
        RateConfig { per_minute: [10.0, 25.0, 50.0], ceiling: [20.0, 100.0, 150.0], burst: [2, 3, 5] }
    }
}

impl RateConfig {
    /// Effectively unlimited pacing, for a local or self-hosted API endpoint.
    pub fn unlimited() -> Self {
        RateConfig { per_minute: [60_000.0; 3], ceiling: [60_000.0; 3], burst: [50; 3] }
    }
}

#[derive(Debug)]
struct TierState {
    interval: Duration,
    min_interval: Duration,
    max_interval: Duration,
    burst: u32,
    /// Theoretical arrival time of the next request.
    tat: Instant,
    blocked_until: Instant,
}

#[derive(Debug)]
pub struct RateLimiter {
    tiers: Mutex<[TierState; 3]>,
}

impl RateLimiter {
    pub fn new(cfg: RateConfig) -> Self {
        let now = Instant::now();
        let mk = |i: usize| {
            let interval = Duration::from_secs_f64(60.0 / cfg.per_minute[i].max(0.001));
            let fastest = Duration::from_secs_f64(60.0 / cfg.ceiling[i].max(cfg.per_minute[i]).max(0.001));
            TierState {
                interval,
                min_interval: fastest,
                max_interval: interval.saturating_mul(6),
                burst: cfg.burst[i].max(1),
                tat: now,
                blocked_until: now,
            }
        };
        RateLimiter { tiers: Mutex::new([mk(0), mk(1), mk(2)]) }
    }

    /// Reserve the next slot in `tier` and return when it's our turn.
    fn reserve(&self, tier: Tier) -> Instant {
        let mut g = self.tiers.lock().unwrap();
        let st = &mut g[tier.idx()];
        let now = Instant::now().max(st.blocked_until);
        if st.tat < now {
            st.tat = now;
        }
        let allowance = st.interval.saturating_mul(st.burst - 1);
        let slot = st.tat.checked_sub(allowance).unwrap_or(now).max(now);
        st.tat += st.interval;
        slot
    }

    /// Wait until a request in `tier` may be sent. Returns false if cancelled.
    pub async fn acquire(&self, tier: Tier, cancel: &CancellationToken) -> bool {
        let slot = self.reserve(tier);
        let now = Instant::now();
        if slot <= now {
            return !cancel.is_cancelled();
        }
        tokio::select! {
            _ = tokio::time::sleep(slot - now) => !cancel.is_cancelled(),
            _ = cancel.cancelled() => false,
        }
    }

    /// Figma said 429: block the tier for `wait`, slow down, and never probe
    /// past 90% of the pace that triggered it again.
    pub fn penalize(&self, tier: Tier, wait: Duration) {
        let mut g = self.tiers.lock().unwrap();
        let st = &mut g[tier.idx()];
        let until = Instant::now() + wait;
        if until > st.blocked_until {
            st.blocked_until = until;
        }
        if st.tat < st.blocked_until {
            st.tat = st.blocked_until;
        }
        let learned = st.interval.mul_f64(1.0 / 0.9);
        if learned > st.min_interval {
            st.min_interval = learned.min(st.max_interval);
        }
        st.interval = st.interval.mul_f64(1.3).min(st.max_interval).max(st.min_interval);
    }

    /// A successful request: creep ~1% faster, up to the learned ceiling.
    pub fn reward(&self, tier: Tier) {
        let mut g = self.tiers.lock().unwrap();
        let st = &mut g[tier.idx()];
        if st.interval > st.min_interval {
            st.interval = st.interval.mul_f64(0.99).max(st.min_interval);
        }
    }

    /// When the tier will next accept a request (for progress display).
    pub fn blocked_until(&self, tier: Tier) -> Option<Instant> {
        let g = self.tiers.lock().unwrap();
        let t = g[tier.idx()].blocked_until;
        (t > Instant::now()).then_some(t)
    }

    /// Current effective pace in requests per minute.
    pub fn per_minute(&self, tier: Tier) -> f64 {
        let g = self.tiers.lock().unwrap();
        60.0 / g[tier.idx()].interval.as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn paces_requests() {
        let rl = RateLimiter::new(RateConfig { per_minute: [60.0, 600.0, 600.0], ceiling: [60.0, 600.0, 600.0], burst: [2, 1, 1] });
        let cancel = CancellationToken::new();
        let start = tokio::time::Instant::now();
        for _ in 0..5 {
            assert!(rl.acquire(Tier::T1, &cancel).await);
        }
        // Two go immediately (burst), the next three are spaced one second apart.
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(2900) && elapsed <= Duration::from_millis(3200), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn honors_penalties() {
        let rl = RateLimiter::new(RateConfig { per_minute: [600.0; 3], ceiling: [600.0; 3], burst: [1; 3] });
        let cancel = CancellationToken::new();
        rl.penalize(Tier::T2, Duration::from_secs(30));
        assert!(rl.blocked_until(Tier::T2).is_some());
        assert!(rl.blocked_until(Tier::T1).is_none());
        let start = tokio::time::Instant::now();
        assert!(rl.acquire(Tier::T2, &cancel).await);
        assert!(start.elapsed() >= Duration::from_secs(29));
        assert!(rl.per_minute(Tier::T2) < 600.0);
    }

    #[test]
    fn probes_up_and_learns_ceiling() {
        let rl = RateLimiter::new(RateConfig { per_minute: [10.0; 3], ceiling: [20.0; 3], burst: [1; 3] });
        for _ in 0..200 {
            rl.reward(Tier::T1);
        }
        assert!((rl.per_minute(Tier::T1) - 20.0).abs() < 0.5, "{}", rl.per_minute(Tier::T1));
        rl.penalize(Tier::T1, Duration::from_millis(1));
        for _ in 0..200 {
            rl.reward(Tier::T1);
        }
        assert!(rl.per_minute(Tier::T1) <= 18.1, "{}", rl.per_minute(Tier::T1));
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_interrupts_waits() {
        let rl = RateLimiter::new(RateConfig { per_minute: [1.0; 3], ceiling: [1.0; 3], burst: [1; 3] });
        let cancel = CancellationToken::new();
        assert!(rl.acquire(Tier::T1, &cancel).await);
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            c2.cancel();
        });
        assert!(!rl.acquire(Tier::T1, &cancel).await);
    }
}
