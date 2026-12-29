use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::header::HeaderMap;
use serde::Deserialize;
use tokio::sync::OwnedMutexGuard;
use tokio::time::{Instant, sleep_until};

// Discord allows 50 requests per second per user token.
const GLOBAL_LIMIT: usize = 50;
const GLOBAL_WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

// With its top-level resource ID: limits apply per channel, guild or webhook.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RouteKey {
    method: Method,
    route: &'static str,
    major: u64,
}

impl RouteKey {
    pub(crate) fn new(method: Method, route: &'static str, major: u64) -> Self {
        Self {
            method,
            route,
            major,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResponseLimits {
    pub(crate) bucket: Option<String>,
    pub(crate) remaining: Option<u32>,
    pub(crate) reset_after: Option<Duration>,
    pub(crate) limited: bool,
    pub(crate) global: bool,
    pub(crate) retry_after: Option<Duration>,
    // A 429's Discord error code, e.g. 20016 for slowmode.
    pub(crate) code: Option<u32>,
}

#[derive(Deserialize)]
struct LimitedBody {
    retry_after: Option<f64>,
    global: Option<bool>,
    code: Option<u32>,
}

pub(super) fn seconds(value: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(value).ok()
}

impl ResponseLimits {
    pub(crate) fn from_response(status: u16, headers: &HeaderMap, body: &[u8]) -> Self {
        let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
        let number = |name: &str| header(name).and_then(|value| value.parse::<f64>().ok());
        let reset_after = number("x-ratelimit-reset-after").and_then(seconds);
        let limited = status == 429;
        let body = limited
            .then(|| serde_json::from_slice::<LimitedBody>(body).ok())
            .flatten();
        let retry_after = limited
            .then(|| {
                body.as_ref()
                    .and_then(|body| body.retry_after)
                    .and_then(seconds)
                    .or(reset_after)
                    .or_else(|| number("retry-after").and_then(seconds))
            })
            .flatten();
        let global = limited
            && (body.as_ref().and_then(|body| body.global) == Some(true)
                || header("x-ratelimit-global") == Some("true"));
        Self {
            bucket: header("x-ratelimit-bucket").map(str::to_owned),
            remaining: header("x-ratelimit-remaining").and_then(|value| value.parse().ok()),
            reset_after,
            limited,
            global,
            retry_after,
            code: body.as_ref().and_then(|body| body.code),
        }
    }
}

#[derive(Default)]
struct Bucket {
    remaining: Option<u32>,
    reset_at: Option<Instant>,
}

#[derive(Default)]
struct Limits {
    // A route's bucket hash, learned from X-RateLimit-Bucket and shared across channels.
    hashes: HashMap<(Method, &'static str), String>,
    buckets: HashMap<(String, u64), Bucket>,
    paused: HashMap<RouteKey, Instant>,
    global_until: Option<Instant>,
    starts: VecDeque<Instant>,
}

impl Limits {
    fn bucket_key(&self, route: &RouteKey) -> (String, u64) {
        let hash = self
            .hashes
            .get(&(route.method, route.route))
            .cloned()
            .unwrap_or_else(|| format!("{:?} {}", route.method, route.route));
        (hash, route.major)
    }

    // None: the request may start now and is counted. Some: try again then.
    fn reserve(&mut self, route: &RouteKey, now: Instant) -> Option<Instant> {
        self.paused.retain(|_, until| *until > now);
        self.buckets
            .retain(|_, bucket| bucket.reset_at.is_some_and(|reset_at| reset_at > now));
        if let Some(at) = self.global_until.filter(|at| *at > now) {
            return Some(at);
        }
        if let Some(at) = self.paused.get(route) {
            return Some(*at);
        }
        let key = self.bucket_key(route);
        if let Some(bucket) = self.buckets.get(&key)
            && bucket.remaining == Some(0)
        {
            return bucket.reset_at;
        }
        while self
            .starts
            .front()
            .is_some_and(|start| now.duration_since(*start) >= GLOBAL_WINDOW)
        {
            self.starts.pop_front();
        }
        if self.starts.len() >= GLOBAL_LIMIT {
            return self.starts.front().map(|oldest| *oldest + GLOBAL_WINDOW);
        }
        self.starts.push_back(now);
        if let Some(bucket) = self.buckets.get_mut(&key) {
            bucket.remaining = bucket
                .remaining
                .map(|remaining| remaining.saturating_sub(1));
        }
        None
    }

    fn finished(&mut self, route: &RouteKey, limits: &ResponseLimits, now: Instant) {
        if let Some(hash) = &limits.bucket {
            self.hashes
                .insert((route.method, route.route), hash.clone());
        }
        // A published message's edits are limited per message, not per route.
        let per_message = limits.code == Some(super::PUBLISHED_EDITS);
        let key = self.bucket_key(route);
        if (limits.remaining.is_some() || limits.reset_after.is_some()) && !per_message {
            let bucket = self.buckets.entry(key).or_default();
            bucket.remaining = limits.remaining;
            bucket.reset_at = limits.reset_after.and_then(|after| now.checked_add(after));
        }
        if let Some(until) = limits
            .retry_after
            .filter(|_| limits.limited && !per_message)
            .and_then(|after| now.checked_add(after))
        {
            if limits.global {
                self.global_until = Some(until);
            } else {
                self.paused.insert(route.clone(), until);
            }
        }
    }
}

// One per token. Requests on one route key run one at a time, in the order they asked;
// a permit holds its route until dropped.
pub(crate) struct RateLimiter {
    lanes: Mutex<HashMap<RouteKey, Arc<tokio::sync::Mutex<()>>>>,
    limits: Mutex<Limits>,
    max_wait: Duration,
}

pub(crate) struct Permit<'a> {
    limiter: &'a RateLimiter,
    route: RouteKey,
    // Behind earlier requests on the route, then waiting for Discord's limits.
    pub(crate) queued: Duration,
    pub(crate) limited: Duration,
    _lane: OwnedMutexGuard<()>,
}

impl RateLimiter {
    pub(crate) fn new(max_wait: Duration) -> Self {
        Self {
            lanes: Mutex::default(),
            limits: Mutex::default(),
            max_wait,
        }
    }

    pub(crate) async fn acquire(&self, route: RouteKey) -> Result<Permit<'_>, Duration> {
        self.acquire_within(route, self.max_wait).await
    }

    // Err with the wait instead of waiting for a limit at all.
    pub(crate) async fn acquire_now(&self, route: RouteKey) -> Result<Permit<'_>, Duration> {
        self.acquire_within(route, Duration::ZERO).await
    }

    async fn acquire_within(
        &self,
        route: RouteKey,
        max_wait: Duration,
    ) -> Result<Permit<'_>, Duration> {
        let lane = {
            let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
            lanes.retain(|_, lane| Arc::strong_count(lane) > 1);
            lanes.entry(route.clone()).or_default().clone()
        };
        let asked = Instant::now();
        // tokio's Mutex is fair, so waiters on one route start in the order they came.
        let guard = lane.lock_owned().await;
        let queued = asked.elapsed();
        let limited = self.reserve(&route, max_wait).await?;
        Ok(Permit {
            limiter: self,
            route,
            queued,
            limited,
            _lane: guard,
        })
    }

    // Ok: how long it waited for a limit; zero when it didn't have to.
    async fn reserve(&self, route: &RouteKey, max_wait: Duration) -> Result<Duration, Duration> {
        let started = Instant::now();
        let mut waited = false;
        loop {
            let now = Instant::now();
            let wait = self
                .limits
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .reserve(route, now);
            match wait {
                Some(at) if at.duration_since(now) > max_wait => {
                    return Err(at.duration_since(now));
                }
                Some(at) => {
                    waited = true;
                    sleep_until(at).await;
                }
                None if waited => return Ok(started.elapsed()),
                None => return Ok(Duration::ZERO),
            }
        }
    }
}

impl Permit<'_> {
    /// Waits until the route may start again, so a retry goes before later requests.
    pub(crate) async fn renew(&self) -> Result<Duration, Duration> {
        self.limiter
            .reserve(&self.route, self.limiter.max_wait)
            .await
    }

    // Discord's Reset-After counts from its answer; the headers are the closest we see of it.
    pub(crate) fn finish(&self, limits: &ResponseLimits, headers_at: Instant) {
        self.limiter
            .limits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished(&self.route, limits, headers_at);
    }
}

#[cfg(test)]
impl RateLimiter {
    // The requests that hold the route's lane or wait for it.
    pub(crate) fn on_lane(&self, route: &RouteKey) -> usize {
        self.lanes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(route)
            .map_or(0, |lane| Arc::strong_count(lane) - 1)
    }
}

#[cfg(test)]
mod tests;
