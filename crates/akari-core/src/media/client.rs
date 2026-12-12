//! The HTTP client for images, shared by every account: no token, none of Discord's headers,
//! no cookies or redirects, only Discord's image hosts, and at most eight downloads at once,
//! the newest first.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::Url;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, RETRY_AFTER, USER_AGENT};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::part::PartFile;
use super::url::Hosts;
use crate::error::{TransportError, TransportErrorKind};
use crate::properties::ClientProperties;
use crate::rest::BuildError;

const IN_FLIGHT: usize = 8;
// Originals the user saves: apart from the images, so a large one never stalls a row.
const SAVES_IN_FLIGHT: usize = 2;
// Chromium's Accept for an <img>.
const IMAGES: &str = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";
// A host that asks for longer is treated as down for now.
const MAX_PAUSE: Duration = Duration::from_secs(60);

/// What one request got.
#[derive(Debug)]
pub(crate) enum Fetched {
    Body(Vec<u8>),
    Status(u16),
    /// 429: the host is paused for `Retry-After`.
    RateLimited,
    /// Not `image/*`.
    NotAnImage,
    TooLarge,
    /// The host isn't one of Discord's image hosts.
    Refused,
    Transport(TransportErrorKind),
    /// `stream` wrote the body to its file: this many bytes.
    File(u64),
    /// `stream` couldn't write its file.
    Io,
}

pub(crate) struct MediaClient {
    http: reqwest::Client,
    hosts: Hosts,
    permits: Arc<Permits>,
    saves: Arc<Permits>,
    // Until when each host (and port) asked for a pause.
    pauses: Mutex<HashMap<(String, u16), Instant>>,
}

impl MediaClient {
    pub(crate) fn new(
        tls: &rustls::ClientConfig,
        properties: &ClientProperties,
        hosts: Hosts,
        https_only: bool,
    ) -> Result<Self, BuildError> {
        let mut tls = tls.clone();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&properties.browser_user_agent)
                .map_err(|_| BuildError::InvalidHeader("user-agent"))?,
        );
        headers.insert(ACCEPT, HeaderValue::from_static(IMAGES));
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .default_headers(headers)
            .https_only(https_only)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            // Per read, so a large file on a slow line still finishes.
            .read_timeout(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(300))
            .build()
            .map_err(|err| BuildError::Transport(TransportError::from_reqwest(err)))?;
        Ok(Self {
            http,
            hosts,
            permits: Permits::new(IN_FLIGHT),
            saves: Permits::new(SAVES_IN_FLIGHT),
            pauses: Mutex::default(),
        })
    }

    pub(crate) fn hosts(&self) -> &Hosts {
        &self.hosts
    }

    fn host(url: &Url) -> (String, u16) {
        (
            url.host_str().unwrap_or_default().to_owned(),
            url.port_or_known_default().unwrap_or(0),
        )
    }

    fn paused_until(&self, url: &Url) -> Option<Instant> {
        self.pauses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&Self::host(url))
            .copied()
            .filter(|until| *until > Instant::now())
    }

    // A slot for `url`'s host once it isn't paused; a pause that began while waiting for the
    // slot is waited out too, without holding it.
    async fn slot_for(&self, permits: &Arc<Permits>, url: &Url) -> Permit {
        loop {
            if let Some(until) = self.paused_until(url) {
                tokio::time::sleep_until(until).await;
            }
            let permit = permits.acquire().await;
            if self.paused_until(url).is_none() {
                return permit;
            }
        }
    }

    fn pause(&self, url: &Url, headers: &HeaderMap) {
        let wait = pause_for(headers);
        self.pauses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(Self::host(url), Instant::now() + wait);
    }

    // The answer to a request for an image of at most `cap` bytes, its body unread.
    async fn begin(&self, url: &Url, cap: usize) -> Result<reqwest::Response, Fetched> {
        let response = match self.http.get(url.clone()).send().await {
            Ok(response) => response,
            Err(err) => return Err(Fetched::Transport(TransportError::from_reqwest(err).kind())),
        };
        let status = response.status().as_u16();
        if status == 429 {
            self.pause(url, response.headers());
            return Err(Fetched::RateLimited);
        }
        if status != 200 {
            return Err(Fetched::Status(status));
        }
        let image = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim_start().starts_with("image/"));
        if !image {
            return Err(Fetched::NotAnImage);
        }
        if response
            .content_length()
            .is_some_and(|length| length > cap as u64)
        {
            return Err(Fetched::TooLarge);
        }
        Ok(response)
    }

    /// One request for an image of at most `cap` bytes.
    pub(crate) async fn fetch(&self, url: &Url, cap: usize) -> Fetched {
        if !self.hosts.allows(url) {
            return Fetched::Refused;
        }
        let _permit = self.slot_for(&self.permits, url).await;
        let mut response = match self.begin(url, cap).await {
            Ok(response) => response,
            Err(failed) => return failed,
        };
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if body.len() + chunk.len() > cap {
                        return Fetched::TooLarge;
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => return Fetched::Body(body),
                Err(err) => return Fetched::Transport(TransportError::from_reqwest(err).kind()),
            }
        }
    }

    /// As `fetch`, the body written to `file` as it arrives, on one of the saves' slots: a
    /// heavy file never stalls a row. The caller deletes a file that isn't whole.
    pub(crate) async fn stream(&self, url: &Url, file: &Path, cap: usize) -> Fetched {
        if !self.hosts.allows(url) {
            return Fetched::Refused;
        }
        let _permit = self.slot_for(&self.saves, url).await;
        let mut response = match self.begin(url, cap).await {
            Ok(response) => response,
            Err(failed) => return failed,
        };
        let Ok(mut file) = tokio::fs::File::create(file).await else {
            return Fetched::Io;
        };
        let mut written = 0;
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if written + chunk.len() > cap {
                        return Fetched::TooLarge;
                    }
                    if file.write_all(&chunk).await.is_err() {
                        return Fetched::Io;
                    }
                    written += chunk.len();
                }
                Ok(None) => break,
                Err(err) => return Fetched::Transport(TransportError::from_reqwest(err).kind()),
            }
        }
        if file.flush().await.is_err() {
            return Fetched::Io;
        }
        Fetched::File(written as u64)
    }

    /// Streams `url` into `part`, whatever its size and type, and lands it at `destination` once
    /// it's whole (`PartFile::land`). Until then `destination` is untouched, also when the future
    /// is dropped; from then on it lands all the same.
    pub(crate) async fn save(
        &self,
        url: &Url,
        part: PartFile,
        destination: &Path,
    ) -> Result<u64, Saved> {
        if !self.hosts.allows(url) {
            return Err(Saved::Refused);
        }
        let _permit = self.slot_for(&self.saves, url).await;
        let mut response = self
            .http
            .get(url.clone())
            .send()
            .await
            .map_err(|_| Saved::Network)?;
        match response.status().as_u16() {
            200 => {}
            429 => {
                self.pause(url, response.headers());
                return Err(Saved::Network);
            }
            status => return Err(Saved::Status(status)),
        }
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = match options.open(part.path()).await {
            Ok(file) => file,
            Err(_) => {
                part.keep();
                return Err(Saved::Io);
            }
        };
        let mut written = 0_u64;
        while let Some(chunk) = response.chunk().await.map_err(|_| Saved::Network)? {
            file.write_all(&chunk).await.map_err(|_| Saved::Io)?;
            written += chunk.len() as u64;
        }
        file.flush().await.map_err(|_| Saved::Io)?;
        drop(file);
        let destination = destination.to_path_buf();
        match tokio::task::spawn_blocking(move || part.land(&destination)).await {
            Ok(Ok(())) => Ok(written),
            _ => Err(Saved::Io),
        }
    }
}

// Bounded before it becomes a Duration, which panics on absurd values.
fn pause_for(headers: &HeaderMap) -> Duration {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map_or(Duration::from_secs(1), |seconds| {
            Duration::from_secs_f64(seconds.min(MAX_PAUSE.as_secs_f64()))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Saved {
    Refused,
    Network,
    Status(u16),
    Io,
}

/// Slots for downloads, given to the newest waiter first: what's on screen now.
pub(crate) struct Permits {
    state: Mutex<PermitState>,
}

struct PermitState {
    free: usize,
    next: u64,
    waiting: BTreeMap<u64, oneshot::Sender<Permit>>,
}

/// A slot, given back when dropped.
pub(crate) struct Permit {
    permits: Option<Arc<Permits>>,
}

impl Permits {
    pub(crate) fn new(slots: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(PermitState {
                free: slots,
                next: 0,
                waiting: BTreeMap::new(),
            }),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, PermitState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) async fn acquire(self: &Arc<Self>) -> Permit {
        loop {
            let waiting = {
                let mut state = self.state();
                if state.free > 0 {
                    state.free -= 1;
                    return Permit {
                        permits: Some(self.clone()),
                    };
                }
                let (sender, receiver) = oneshot::channel();
                let turn = state.next;
                state.next += 1;
                state.waiting.insert(turn, sender);
                receiver
            };
            if let Ok(permit) = waiting.await {
                return permit;
            }
        }
    }

    // A waiter that gave up refuses the slot, which goes to the next newest.
    fn release(self: &Arc<Self>) {
        let mut state = self.state();
        while let Some((_, sender)) = state.waiting.pop_last() {
            let permit = Permit {
                permits: Some(self.clone()),
            };
            match sender.send(permit) {
                Ok(()) => return,
                Err(mut refused) => refused.permits = None,
            }
        }
        state.free += 1;
    }

    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.state().waiting.len()
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(permits) = self.permits.take() {
            permits.release();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    async fn queued(permits: &Arc<Permits>, count: usize) {
        tokio::time::timeout(WAIT, async {
            while permits.waiting() < count {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {count} waiters"));
    }

    #[test]
    fn retry_after_is_bounded_and_never_panics() {
        let pause = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(RETRY_AFTER, HeaderValue::from_str(value).unwrap());
            pause_for(&headers)
        };

        assert_eq!(pause("0.3"), Duration::from_millis(300));
        assert_eq!(pause("99999999999999999999"), MAX_PAUSE);
        assert_eq!(pause("1e300"), MAX_PAUSE);
        assert_eq!(pause("-5"), Duration::from_secs(1));
        assert_eq!(pause("NaN"), Duration::from_secs(1));
        assert_eq!(pause("soon"), Duration::from_secs(1));
        assert_eq!(pause_for(&HeaderMap::new()), Duration::from_secs(1));
    }

    #[tokio::test]
    async fn the_newest_waiter_gets_the_next_slot() {
        let permits = Permits::new(1);
        let held = permits.acquire().await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for name in ["first", "second", "third"] {
            let shared = permits.clone();
            let order = order.clone();
            tasks.push(tokio::spawn(async move {
                let _permit = shared.acquire().await;
                order.lock().unwrap().push(name);
                tokio::task::yield_now().await;
            }));
            queued(&permits, tasks.len()).await;
        }

        drop(held);
        for task in tasks {
            tokio::time::timeout(WAIT, task)
                .await
                .expect("waiter task never finished")
                .unwrap();
        }

        assert_eq!(*order.lock().unwrap(), ["third", "second", "first"]);
    }

    #[tokio::test]
    async fn a_waiter_that_gave_up_passes_its_slot_on() {
        let permits = Permits::new(1);
        let held = permits.acquire().await;
        let gave_up = {
            let permits = permits.clone();
            tokio::spawn(async move { permits.acquire().await })
        };
        queued(&permits, 1).await;
        gave_up.abort();
        let _ = gave_up.await;

        drop(held);

        let again = tokio::time::timeout(WAIT, permits.acquire()).await;
        assert!(again.is_ok(), "the slot came back");
    }

    #[tokio::test]
    async fn no_more_than_the_slots_at_once() {
        let permits = Permits::new(3);
        let running = Arc::new(Mutex::new((0, 0)));
        let tasks: Vec<_> = (0..20)
            .map(|_| {
                let permits = permits.clone();
                let running = running.clone();
                tokio::spawn(async move {
                    let _permit = permits.acquire().await;
                    {
                        let mut running = running.lock().unwrap();
                        running.0 += 1;
                        running.1 = running.1.max(running.0);
                    }
                    tokio::task::yield_now().await;
                    running.lock().unwrap().0 -= 1;
                })
            })
            .collect();

        for task in tasks {
            tokio::time::timeout(WAIT, task)
                .await
                .expect("permit task never finished")
                .unwrap();
        }

        let (now, most) = *running.lock().unwrap();
        assert_eq!(now, 0);
        assert!((1..=3).contains(&most), "{most}");
    }

    // A media client for a server that has one file.
    async fn serving_a_file() -> (wiremock::MockServer, MediaClient, Url) {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::builder().start().await;
        Mock::given(method("GET"))
            .and(path("/attachments/1/2/file.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"downloaded".as_slice()))
            .mount(&server)
            .await;
        let base = Url::parse(&server.uri()).unwrap();
        let media = MediaClient {
            http: reqwest::Client::new(),
            hosts: Hosts::new(base.clone(), base.clone()),
            permits: Permits::new(IN_FLIGHT),
            saves: Permits::new(SAVES_IN_FLIGHT),
            pauses: Mutex::new(HashMap::new()),
        };
        let url = base.join("/attachments/1/2/file.bin").unwrap();
        (server, media, url)
    }

    #[tokio::test]
    async fn save_refuses_preexisting_part_file() {
        use crate::cache::tests::TempDir;

        let (_server, media, url) = serving_a_file().await;
        let dir = TempDir::new();
        let part_path = dir.path().join("existing.part");
        std::fs::write(&part_path, b"pre-existing").unwrap();
        let destination = dir.path().join("out.bin");

        let result = media
            .save(&url, PartFile::new(part_path.clone()), &destination)
            .await;

        assert_eq!(result, Err(Saved::Io));
        assert!(!destination.exists());
        assert_eq!(std::fs::read(&part_path).unwrap(), b"pre-existing");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_saved_file_gets_the_usual_permissions() {
        use crate::cache::tests::TempDir;
        use std::os::unix::fs::PermissionsExt;

        let (_server, media, url) = serving_a_file().await;
        let dir = TempDir::new();
        let destination = dir.path().join("out.bin");
        let usual = dir.path().join("usual.bin");
        std::fs::File::create(&usual).unwrap();

        let result = media
            .save(
                &url,
                PartFile::new(dir.path().join("out.part")),
                &destination,
            )
            .await;

        assert_eq!(result, Ok(10));
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&destination), mode(&usual));
    }
}
