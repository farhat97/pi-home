//! The CTA key and Metra token travel in query strings, so they must never
//! reach logs, error text or the screen. Failing requests are captured at
//! TRACE for everything (reqwest and hyper included), stricter than the
//! `info` default.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use pihome_ui::Theme;
use pihome_ui::testing::{buffer_text, render};
use transit_tui::config::{Cta, Metra};
use transit_tui::cta_api;
use transit_tui::cta_model::{CtaModel, CtaUpdate};
use transit_tui::metra_api;
use transit_tui::metra_model::{MetraModel, MetraUpdate};
use transit_tui::view::{Context, draw_cta, draw_metra};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "TOPSECRETCTAKEY123";
const TOKEN: &str = "TOPSECRETMETRATOKEN456";

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Capture {
        self.clone()
    }
}

fn cta(base: &str) -> cta_api::Client {
    cta_api::Client::new(&Cta {
        key: KEY.into(),
        station: "41320".into(),
        per_direction: 2,
        refresh_s: 30,
        alerts_refresh_s: 300,
        arrivals_url: format!("{base}/arrivals"),
        alerts_url: format!("{base}/alerts"),
    })
}

fn metra(base: &str) -> metra_api::Client {
    metra_api::Client::new(&Metra {
        token: TOKEN.into(),
        stop_id: "RAVENSWOOD".into(),
        per_direction: 3,
        refresh_s: 30,
        alerts_refresh_s: 300,
        api_url: base.into(),
        gtfs_url: format!("{base}/gtfs.zip"),
    })
}

async fn server(status: u16, body: &str) -> MockServer {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .mount(&s)
        .await;
    s
}

#[tokio::test]
async fn keys_never_appear_in_logs_errors_or_screens() {
    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(capture.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let mut texts: Vec<String> = Vec::new();
    // Every way a request can fail, for both agencies.
    let closed = "http://127.0.0.1:1";
    let s500 = server(500, "oops").await;
    let s401 = server(401, "").await;
    let garbage = server(200, "<html>not what you wanted</html>").await;
    for base in [closed.to_owned(), s500.uri(), s401.uri(), garbage.uri()] {
        let (c, m) = (cta(&base), metra(&base));
        let results: Vec<String> = vec![
            format!("{:?}", c.arrivals().await.map(|_| ()).unwrap_err()),
            format!("{:?}", c.alerts().await.map(|_| ()).unwrap_err()),
            format!("{:?}", m.trip_updates().await.map(|_| ()).unwrap_err()),
            format!("{:?}", m.alerts().await.map(|_| ()).unwrap_err()),
        ];
        texts.extend(results);
    }

    // And what those errors look like once they reach the models and the screen.
    let theme = Theme::basic16();
    let now = Instant::now();
    let cx = Context {
        theme: &theme,
        indicator: None,
        now,
        wall: 0,
        title: "transit",
        refresh: std::time::Duration::from_secs(30),
    };
    let mut cm = CtaModel::new(2);
    cm.apply(CtaUpdate::Arrivals(cta(closed).arrivals().await), now);
    let buf = render(60, 20, |f| draw_cta(f, &cm, "41320", &cx));
    texts.push(buffer_text(&buf));
    let mut mm = MetraModel::new("RAVENSWOOD", 3);
    mm.apply(
        MetraUpdate::Updates(metra(&s401.uri()).trip_updates().await),
        now,
    );
    let buf = render(60, 20, |f| draw_metra(f, &mm, &cx));
    texts.push(buffer_text(&buf));

    let logs = String::from_utf8_lossy(&capture.0.lock().unwrap()).into_owned();
    assert!(
        !logs.is_empty(),
        "expected the HTTP stack to log something at TRACE"
    );
    texts.push(logs);
    for (i, t) in texts.iter().enumerate() {
        assert!(!t.contains(KEY), "CTA key leaked in text #{i}: {t}");
        assert!(!t.contains(TOKEN), "Metra token leaked in text #{i}: {t}");
        assert!(
            !t.contains("api_token="),
            "token parameter leaked in text #{i}: {t}"
        );
        assert!(
            !t.contains("key="),
            "key parameter leaked in text #{i}: {t}"
        );
    }
}
