//! HTTP plumbing shared by both agencies. Both APIs take their secret in the
//! query string, so errors are stripped of their URL before anyone logs them.

use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(8);

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(concat!("pihome-transit-tui/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

/// A short, URL-free description of a transport error.
pub fn describe(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut cur: &(dyn std::error::Error + 'static) = &e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    cur.to_string()
}

/// True for errors that mean "no connection / no answer".
pub fn is_unreachable(e: &reqwest::Error) -> bool {
    e.is_connect() || e.is_timeout() || e.is_request()
}
