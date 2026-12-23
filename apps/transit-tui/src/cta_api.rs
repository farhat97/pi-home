//! CTA Train Tracker (arrivals) and Customer Alerts clients.
//!
//! Arrivals errors arrive with HTTP 200 and a non-zero `errCd`; they are
//! classified by code and message text. The exact codes still need pinning
//! against live responses (see tasks 2.1/2.4), so unknown ones surface as
//! `Decode` with CTA's own message instead of being guessed.

use serde::Deserialize;

use crate::http;
use crate::timefmt::parse_naive_ts;

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum CtaError {
    #[error("CTA unreachable: {0}")]
    Network(String),
    #[error("CTA API key rejected: {0}")]
    Auth(String),
    #[error("CTA station not found: {0}")]
    Station(String),
    #[error("unexpected CTA response: {0}")]
    Decode(String),
}

/// One predicted arrival.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    /// CTA route code: Red, Blue, Brn, G, Org, P, Pink, Y.
    pub line: String,
    pub dest: String,
    /// `trDr`: 1 or 5 on the Train Tracker API.
    pub dir: String,
    /// Seconds from the prediction time to the predicted arrival.
    pub eta_secs: i64,
    pub approaching: bool,
    pub delayed: bool,
    pub scheduled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrivals {
    pub station: String,
    pub items: Vec<Arrival>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub headline: String,
    /// Route codes/names impacted, first one used as the prefix.
    pub lines: Vec<String>,
    pub severity: i32,
}

#[derive(Deserialize)]
struct ArrivalsDoc {
    ctatt: Ctatt,
}

#[derive(Deserialize)]
struct Ctatt {
    #[serde(rename = "errCd")]
    err_cd: Option<String>,
    #[serde(rename = "errNm")]
    err_nm: Option<String>,
    #[serde(default)]
    eta: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Eta {
    #[serde(rename = "staNm")]
    sta_nm: Option<String>,
    rt: Option<String>,
    #[serde(rename = "destNm")]
    dest_nm: Option<String>,
    #[serde(rename = "trDr")]
    tr_dr: Option<String>,
    prdt: String,
    #[serde(rename = "arrT")]
    arr_t: String,
    #[serde(rename = "isApp", default)]
    is_app: Option<String>,
    #[serde(rename = "isSch", default)]
    is_sch: Option<String>,
    #[serde(rename = "isDly", default)]
    is_dly: Option<String>,
}

fn flag(v: &Option<String>) -> bool {
    v.as_deref() == Some("1")
}

/// Decodes an arrivals response body. Bad rows are dropped, not fatal.
pub fn parse_arrivals(body: &str, station_id: &str) -> Result<Arrivals, CtaError> {
    let doc: ArrivalsDoc =
        serde_json::from_str(body).map_err(|e| CtaError::Decode(e.to_string()))?;
    let t = doc.ctatt;
    let code = t.err_cd.as_deref().unwrap_or("0").trim();
    if code != "0" {
        let msg = t.err_nm.unwrap_or_else(|| format!("error code {code}"));
        let low = msg.to_ascii_lowercase();
        return Err(if matches!(code, "100" | "101") || low.contains("key") {
            CtaError::Auth(msg)
        } else if low.contains("station") || low.contains("mapid") || low.contains("stop") {
            CtaError::Station(format!("{station_id}: {msg}"))
        } else {
            CtaError::Decode(msg)
        });
    }
    let mut station = String::new();
    let mut items = Vec::new();
    for raw in t.eta {
        let Ok(e) = serde_json::from_value::<Eta>(raw) else {
            tracing::debug!("dropping malformed CTA eta row");
            continue;
        };
        let (Some(p), Some(a)) = (parse_naive_ts(&e.prdt), parse_naive_ts(&e.arr_t)) else {
            tracing::debug!("dropping CTA row with bad timestamps");
            continue;
        };
        if station.is_empty() {
            station = e.sta_nm.clone().unwrap_or_default();
        }
        items.push(Arrival {
            line: e.rt.unwrap_or_default(),
            dest: e.dest_nm.unwrap_or_default(),
            dir: e.tr_dr.unwrap_or_default(),
            eta_secs: a - p,
            approaching: flag(&e.is_app),
            delayed: flag(&e.is_dly),
            scheduled: flag(&e.is_sch),
        });
    }
    Ok(Arrivals { station, items })
}

#[derive(Deserialize)]
struct AlertsDoc {
    #[serde(rename = "CTAAlerts")]
    doc: AlertsBody,
}

#[derive(Deserialize)]
struct AlertsBody {
    #[serde(rename = "ErrorCode")]
    code: Option<String>,
    #[serde(rename = "ErrorMessage")]
    message: Option<String>,
    #[serde(rename = "Alert", default)]
    alerts: OneOrMany<RawAlert>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany<T> {
    Many(Vec<T>),
    One(T),
}

impl<T> Default for OneOrMany<T> {
    fn default() -> Self {
        Self::Many(Vec::new())
    }
}

impl<T> OneOrMany<T> {
    fn into_vec(self) -> Vec<T> {
        match self {
            Self::Many(v) => v,
            Self::One(x) => vec![x],
        }
    }
}

#[derive(Deserialize)]
struct RawAlert {
    #[serde(rename = "Headline")]
    headline: Option<String>,
    #[serde(rename = "SeverityScore")]
    severity: Option<String>,
    #[serde(rename = "ImpactedService")]
    impacted: Option<Impacted>,
}

#[derive(Deserialize)]
struct Impacted {
    #[serde(rename = "Service", default)]
    service: OneOrMany<Service>,
}

#[derive(Deserialize)]
struct Service {
    #[serde(rename = "ServiceType")]
    kind: Option<String>,
    #[serde(rename = "ServiceId")]
    id: Option<String>,
}

/// Decodes an alerts response, most severe first.
pub fn parse_alerts(body: &str) -> Result<Vec<Alert>, CtaError> {
    let doc: AlertsDoc = serde_json::from_str(body).map_err(|e| CtaError::Decode(e.to_string()))?;
    if let Some(code) = doc.doc.code.as_deref()
        && code != "0"
    {
        return Err(CtaError::Decode(
            doc.doc
                .message
                .unwrap_or_else(|| format!("alerts error {code}")),
        ));
    }
    let mut out: Vec<Alert> = doc
        .doc
        .alerts
        .into_vec()
        .into_iter()
        .filter_map(|a| {
            let headline = a.headline?;
            let lines = a
                .impacted
                .map(|i| i.service.into_vec())
                .unwrap_or_default()
                .into_iter()
                // "R" routes only: station entries ("T") aren't lines.
                .filter(|s| s.kind.as_deref() == Some("R"))
                .filter_map(|s| s.id)
                .collect();
            Some(Alert {
                headline,
                lines,
                severity: a.severity.and_then(|s| s.trim().parse().ok()).unwrap_or(0),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then(a.headline.cmp(&b.headline))
    });
    Ok(out)
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    arrivals_url: String,
    alerts_url: String,
    key: String,
    station: String,
}

impl Client {
    pub fn new(cfg: &crate::config::Cta) -> Self {
        Self {
            http: http::client(),
            arrivals_url: cfg.arrivals_url.clone(),
            alerts_url: cfg.alerts_url.clone(),
            key: cfg.key.clone(),
            station: cfg.station.clone(),
        }
    }

    async fn get(&self, url: &str, query: &[(&str, &str)]) -> Result<String, CtaError> {
        let resp = self.http.get(url).query(query).send().await.map_err(|e| {
            if http::is_unreachable(&e) {
                CtaError::Network(http::describe(e))
            } else {
                CtaError::Decode(http::describe(e))
            }
        })?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CtaError::Network(format!("HTTP {status}")));
        }
        resp.text()
            .await
            .map_err(|e| CtaError::Network(http::describe(e)))
    }

    pub async fn arrivals(&self) -> Result<Arrivals, CtaError> {
        let body = self
            .get(
                &self.arrivals_url,
                &[
                    ("key", &self.key),
                    ("mapid", &self.station),
                    ("outputType", "JSON"),
                ],
            )
            .await?;
        parse_arrivals(&body, &self.station)
    }

    pub async fn alerts(&self) -> Result<Vec<Alert>, CtaError> {
        let body = self
            .get(
                &self.alerts_url,
                &[
                    ("outputType", "JSON"),
                    ("activeonly", "true"),
                    ("stationid", &self.station),
                ],
            )
            .await?;
        parse_alerts(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const OK: &str = include_str!("../tests/fixtures/cta/arrivals_ok.json");
    const EMPTY: &str = include_str!("../tests/fixtures/cta/arrivals_empty.json");
    const BAD_KEY: &str = include_str!("../tests/fixtures/cta/arrivals_bad_key.json");
    const BAD_STATION: &str = include_str!("../tests/fixtures/cta/arrivals_bad_station.json");
    const A_MANY: &str = include_str!("../tests/fixtures/cta/alerts_many.json");
    const A_ONE: &str = include_str!("../tests/fixtures/cta/alerts_one.json");
    const A_NONE: &str = include_str!("../tests/fixtures/cta/alerts_none.json");

    fn client(server: &MockServer) -> Client {
        Client::new(&crate::config::Cta {
            key: "SECRETKEY".into(),
            station: "41320".into(),
            per_direction: 2,
            refresh_s: 30,
            alerts_refresh_s: 300,
            arrivals_url: format!("{}/arrivals", server.uri()),
            alerts_url: format!("{}/alerts", server.uri()),
        })
    }

    async fn serve(path: &str, status: u16, body: &str) -> MockServer {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(wiremock::matchers::path(path))
            .respond_with(ResponseTemplate::new(status).set_body_string(body))
            .mount(&s)
            .await;
        s
    }

    #[tokio::test]
    async fn arrivals_success_drops_bad_row() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(query_param("key", "SECRETKEY"))
            .and(query_param("mapid", "41320"))
            .and(query_param("outputType", "JSON"))
            .respond_with(ResponseTemplate::new(200).set_body_string(OK))
            .mount(&s)
            .await;
        let a = client(&s).arrivals().await.unwrap();
        assert_eq!(a.station, "Belmont");
        assert_eq!(a.items.len(), 7, "malformed row dropped");
        let first = &a.items[0];
        assert_eq!(
            (first.line.as_str(), first.dest.as_str(), first.eta_secs),
            ("Red", "Howard", 240)
        );
        assert!(a.items[1].approaching);
        assert!(a.items[2].scheduled);
        assert!(
            a.items
                .iter()
                .any(|x| x.delayed && x.dest == "95th/Dan Ryan")
        );
    }

    #[tokio::test]
    async fn arrivals_empty() {
        let s = serve("/arrivals", 200, EMPTY).await;
        let a = client(&s).arrivals().await.unwrap();
        assert!(a.items.is_empty());
    }

    #[tokio::test]
    async fn arrivals_errors_in_http_200() {
        let s = serve("/arrivals", 200, BAD_KEY).await;
        assert!(
            matches!(client(&s).arrivals().await, Err(CtaError::Auth(m)) if m.contains("API key"))
        );
        let s = serve("/arrivals", 200, BAD_STATION).await;
        assert!(
            matches!(client(&s).arrivals().await, Err(CtaError::Station(m)) if m.contains("41320"))
        );
    }

    #[tokio::test]
    async fn arrivals_http_500_and_garbage() {
        let s = serve("/arrivals", 500, "oops").await;
        assert!(
            matches!(client(&s).arrivals().await, Err(CtaError::Network(m)) if m.contains("500"))
        );
        let s = serve("/arrivals", 200, "<html>").await;
        assert!(matches!(
            client(&s).arrivals().await,
            Err(CtaError::Decode(_))
        ));
    }

    #[tokio::test]
    async fn unreachable_is_network_error_without_secret() {
        let s = MockServer::start().await;
        let mut c = client(&s);
        c.arrivals_url = "http://127.0.0.1:1/arrivals".into(); // closed port
        let err = c.arrivals().await.unwrap_err();
        assert!(matches!(err, CtaError::Network(_)), "{err:?}");
        let text = err.to_string();
        assert!(
            !text.contains("SECRETKEY") && !text.contains("key="),
            "{text}"
        );
    }

    #[test]
    fn alerts_shapes() {
        assert_eq!(parse_alerts(A_NONE).unwrap(), vec![]);
        let one = parse_alerts(A_ONE).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].lines, vec!["Red"]);
        let many = parse_alerts(A_MANY).unwrap();
        assert_eq!(many.len(), 3);
        // Most severe first; station entries are not lines.
        assert_eq!(many[0].severity, 60);
        assert_eq!(many[0].lines, vec!["Brn", "P"]);
        assert!(many[2].lines.is_empty());
    }

    #[tokio::test]
    async fn alerts_client_filters_by_station() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(query_param("stationid", "41320"))
            .and(query_param("activeonly", "true"))
            .respond_with(ResponseTemplate::new(200).set_body_string(A_MANY))
            .mount(&s)
            .await;
        assert_eq!(client(&s).alerts().await.unwrap().len(), 3);
    }
}
