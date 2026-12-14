//! Shared HTTP plumbing: client construction, rate limiting and retries.

use std::time::Duration;

use reqwest::{RequestBuilder, Response, StatusCode, Url};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::error::{DataError, Result};

/// A browser-like User-Agent. Several unofficial endpoints (Yahoo, FI)
/// reject requests without one.
pub const BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

/// Build an HTTP client with sensible timeouts.
pub fn client(user_agent: &str) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .gzip(true)
        .build()?)
}

/// Spaces requests at least `min_interval` apart. Cheap and good enough for
/// the low request rates used here.
#[derive(Debug)]
pub struct RateLimiter {
    min_interval: Duration,
    next_free: Mutex<Option<Instant>>,
}

impl RateLimiter {
    pub fn new(min_interval: Duration) -> Self {
        RateLimiter {
            min_interval,
            next_free: Mutex::new(None),
        }
    }

    /// `requests` per `per`, e.g. 25 per minute.
    pub fn per(requests: u32, per: Duration) -> Self {
        Self::new(per / requests.max(1))
    }

    /// Wait until a request may be sent.
    pub async fn acquire(&self) {
        let wait_until = {
            let mut next = self.next_free.lock().await;
            let now = Instant::now();
            let slot = match *next {
                Some(t) if t > now => t,
                _ => now,
            };
            *next = Some(slot + self.min_interval);
            slot
        };
        tokio::time::sleep_until(wait_until).await;
    }

    /// Push the next slot back, e.g. after the server reported exhaustion.
    pub async fn pause_for(&self, d: Duration) {
        let mut next = self.next_free.lock().await;
        let until = Instant::now() + d;
        if next.is_none_or(|t| t < until) {
            *next = Some(until);
        }
    }
}

/// Retry policy for transient failures (429, 5xx, timeouts).
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    pub attempts: u32,
    pub base_delay: Duration,
}

impl Default for Retry {
    fn default() -> Self {
        Retry {
            attempts: 3,
            base_delay: Duration::from_secs(2),
        }
    }
}

/// Send a request, retrying transient failures with exponential back-off.
/// `make` builds a fresh request for each attempt. Non-success statuses that
/// are not transient become [`DataError::Status`].
pub async fn send_with_retry<F>(make: F, retry: Retry, limiter: Option<&RateLimiter>) -> Result<Response>
where
    F: Fn() -> RequestBuilder,
{
    let mut attempt = 0;
    loop {
        if let Some(l) = limiter {
            l.acquire().await;
        }
        attempt += 1;
        let last = attempt >= retry.attempts;
        let delay = retry.base_delay * 2u32.pow(attempt - 1);
        match make().send().await {
            Ok(resp) if resp.status().is_success() => return Ok(resp),
            Ok(resp) => {
                let status = resp.status();
                let url = redacted(resp.url());
                let transient = status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
                if !transient || last {
                    return Err(if status == StatusCode::TOO_MANY_REQUESTS {
                        DataError::RateLimited(url)
                    } else {
                        DataError::Status {
                            url,
                            status: status.as_u16(),
                        }
                    });
                }
                let wait = retry_after(&resp).unwrap_or(delay);
                tracing::debug!(%url, %status, ?wait, "transient HTTP status, retrying");
                if let Some(l) = limiter {
                    l.pause_for(wait).await;
                } else {
                    tokio::time::sleep(wait).await;
                }
            }
            Err(e) if !last && (e.is_timeout() || e.is_connect()) => {
                let e = DataError::from(e);
                tracing::debug!(error = %e, "transient HTTP error, retrying");
                tokio::time::sleep(delay).await;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Query parameters whose values are credentials (EODHD's `api_token`, and
/// the usual names other APIs use).
const SECRET_PARAMS: [&str; 6] = ["api_token", "apikey", "api_key", "token", "access_token", "key"];

/// `url` with the values of credential parameters replaced, so it can go
/// into errors, logs and the UI.
pub fn redact_url(url: &mut Url) {
    if !url.query_pairs().any(|(k, _)| is_secret(&k)) {
        return;
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| {
            let v = if is_secret(&k) {
                "REDACTED".to_owned()
            } else {
                v.into_owned()
            };
            (k.into_owned(), v)
        })
        .collect();
    url.query_pairs_mut().clear().extend_pairs(pairs);
}

fn redacted(url: &Url) -> String {
    let mut u = url.clone();
    redact_url(&mut u);
    u.to_string()
}

fn is_secret(name: &str) -> bool {
    SECRET_PARAMS.iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// Parse `Retry-After` (seconds) or the IETF `RateLimit-Reset` header.
fn retry_after(resp: &Response) -> Option<Duration> {
    ["retry-after", "ratelimit-reset"].iter().find_map(|h| {
        resp.headers()
            .get(*h)?
            .to_str()
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
            .map(|s| Duration::from_secs(s.min(120)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_in_urls_are_redacted() {
        let mut u: Url = "https://eodhd.com/api/eod/X.EUFUND?api_token=s3cret&fmt=json&from=2026-01-01"
            .parse()
            .unwrap();
        redact_url(&mut u);
        let s = u.to_string();
        assert!(!s.contains("s3cret"), "{s}");
        assert!(
            s.contains("api_token=REDACTED") && s.contains("fmt=json") && s.contains("from=2026-01-01"),
            "{s}"
        );
        let mut plain: Url = "https://query1.finance.yahoo.com/v8/finance/spark?symbols=AAPL"
            .parse()
            .unwrap();
        let before = plain.clone();
        redact_url(&mut plain);
        assert_eq!(plain, before);
    }

    #[tokio::test]
    async fn status_errors_do_not_carry_the_key() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(429))
            .mount(&server)
            .await;
        let client = reqwest::Client::new();
        let url = format!("{}/api/eod/X?api_token=s3cret", server.uri());
        let retry = Retry {
            attempts: 1,
            base_delay: Duration::from_millis(1),
        };
        let err = send_with_retry(|| client.get(&url), retry, None).await.unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, DataError::RateLimited(_)), "{text}");
        assert!(!text.contains("s3cret"), "{text}");
    }

    #[tokio::test]
    async fn transport_errors_do_not_carry_the_key() {
        // Nothing listens on port 9 of localhost: the request fails to connect.
        let client = reqwest::Client::new();
        let e = client
            .get("http://127.0.0.1:9/x?api_token=s3cret")
            .send()
            .await
            .unwrap_err();
        let text = format!("{}", DataError::from(e));
        assert!(!text.contains("s3cret"), "{text}");
    }
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test(start_paused = true)]
    async fn limiter_spaces_requests() {
        let l = RateLimiter::new(Duration::from_secs(1));
        let start = Instant::now();
        l.acquire().await;
        l.acquire().await;
        l.acquire().await;
        assert!(Instant::now() - start >= Duration::from_secs(2));
    }

    #[tokio::test]
    async fn retries_429_then_succeeds() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .mount(&server)
            .await;
        let c = client("test").unwrap();
        let retry = Retry {
            attempts: 3,
            base_delay: Duration::from_millis(1),
        };
        let resp = send_with_retry(|| c.get(server.uri()), retry, None).await.unwrap();
        assert_eq!(resp.text().await.unwrap(), "ok");
    }

    #[tokio::test]
    async fn non_transient_status_fails_fast() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&server)
            .await;
        let c = client("test").unwrap();
        let err = send_with_retry(|| c.get(server.uri()), Retry::default(), None)
            .await
            .unwrap_err();
        assert!(matches!(err, DataError::Status { status: 404, .. }));
    }
}
