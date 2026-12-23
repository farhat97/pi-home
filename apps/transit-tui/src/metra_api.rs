//! Metra GTFS-realtime client: trip updates and alerts.
//!
//! Host `gtfspublic.metrarr.com`. Confirmed against the live API with a real
//! key: the trip updates path answers 200 to both `?api_token=` and an
//! `Authorization: Bearer` header (an `X-API-Key` header gets 401). The legacy
//! `gtfsapi.metrarail.com` host no longer resolves. NOT yet confirmed: the
//! alerts path (assumed to mirror the trip updates path) and that both
//! responses are GTFS-realtime protobuf. Everything else here is covered by
//! synthetic feeds built with the same message types.

use prost::Message;

use crate::http;
use crate::metra_proto::{self as pb, FeedMessage};

pub const TRIP_UPDATES_PATH: &str = "/gtfs/public/tripupdates";
pub const ALERTS_PATH: &str = "/gtfs/public/alerts";

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum MetraError {
    #[error("Metra unreachable: {0}")]
    Network(String),
    #[error("Metra token rejected: {0}")]
    Auth(String),
    #[error("Metra stop not found: {0}")]
    Stop(String),
    #[error("Metra schedule unavailable: {0}")]
    Schedule(String),
    #[error("unexpected Metra response: {0}")]
    Decode(String),
}

/// What the feed says about one trip at the configured stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TripInfo {
    pub trip_id: String,
    pub start_date: Option<String>,
    pub canceled: bool,
    /// The stop is skipped on this trip.
    pub skipped: bool,
    /// Predicted departure (or arrival) at the stop, Unix seconds.
    pub predicted: Option<i64>,
    /// Delay at the stop in seconds, when the feed gives one instead of a time.
    pub delay: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TripUpdates {
    /// Feed header timestamp, Unix seconds.
    pub feed_time: Option<i64>,
    pub trips: Vec<TripInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetraAlert {
    pub header: String,
    pub routes: Vec<String>,
    pub stops: Vec<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
}

impl MetraAlert {
    pub fn active_at(&self, now: i64) -> bool {
        self.start.is_none_or(|s| s <= now) && self.end.is_none_or(|e| now <= e)
    }
}

fn decode(bytes: &[u8]) -> Result<FeedMessage, MetraError> {
    FeedMessage::decode(bytes).map_err(|e| MetraError::Decode(e.to_string()))
}

/// Keeps only what concerns `stop_id`.
pub fn parse_trip_updates(bytes: &[u8], stop_id: &str) -> Result<TripUpdates, MetraError> {
    let feed = decode(bytes)?;
    let mut out = TripUpdates {
        feed_time: feed.header.and_then(|h| h.timestamp).map(|t| t as i64),
        trips: Vec::new(),
    };
    for ent in feed.entity {
        if ent.is_deleted == Some(true) {
            continue;
        }
        let Some(tu) = ent.trip_update else { continue };
        let Some(trip) = tu.trip else { continue };
        let Some(trip_id) = trip.trip_id else {
            continue;
        };
        let canceled = trip.schedule_relationship == Some(pb::TRIP_CANCELED);
        let here = tu
            .stop_time_update
            .iter()
            .find(|s| s.stop_id.as_deref() == Some(stop_id));
        if here.is_none() && !canceled {
            continue;
        }
        let (mut predicted, mut delay, mut skipped) = (None, None, false);
        if let Some(s) = here {
            skipped = s.schedule_relationship == Some(pb::STOP_SKIPPED);
            let ev = s
                .departure
                .as_ref()
                .filter(|e| e.time.is_some() || e.delay.is_some())
                .or(s.arrival.as_ref());
            if let Some(ev) = ev {
                predicted = ev.time.filter(|t| *t > 0);
                delay = ev.delay.map(i64::from);
            }
        }
        if predicted.is_none() && delay.is_none() {
            delay = tu.delay.map(i64::from);
        }
        out.trips.push(TripInfo {
            trip_id,
            start_date: trip.start_date,
            canceled,
            skipped,
            predicted,
            delay,
        });
    }
    Ok(out)
}

pub fn parse_alerts(bytes: &[u8]) -> Result<Vec<MetraAlert>, MetraError> {
    let feed = decode(bytes)?;
    let mut out = Vec::new();
    for ent in feed.entity {
        let Some(a) = ent.alert else { continue };
        let Some(header) = a
            .header_text
            .as_ref()
            .and_then(|t| t.first())
            .map(str::to_owned)
        else {
            continue;
        };
        let period = a.active_period.first();
        out.push(MetraAlert {
            header,
            routes: a
                .informed_entity
                .iter()
                .filter_map(|e| e.route_id.clone())
                .collect(),
            stops: a
                .informed_entity
                .iter()
                .filter_map(|e| e.stop_id.clone())
                .collect(),
            start: period.and_then(|p| p.start).map(|v| v as i64),
            end: period.and_then(|p| p.end).map(|v| v as i64),
        });
    }
    // Newest first; undated last.
    out.sort_by(|a, b| b.start.cmp(&a.start).then(a.header.cmp(&b.header)));
    Ok(out)
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
    stop_id: String,
}

impl Client {
    pub fn new(cfg: &crate::config::Metra) -> Self {
        Self {
            http: http::client(),
            base: cfg.api_url.trim_end_matches('/').to_owned(),
            token: cfg.token.clone(),
            stop_id: cfg.stop_id.clone(),
        }
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>, MetraError> {
        let url = format!("{}{path}", self.base);
        let resp = self
            .http
            .get(&url)
            .query(&[("api_token", self.token.as_str())])
            .send()
            .await
            .map_err(|e| {
                if http::is_unreachable(&e) {
                    MetraError::Network(http::describe(e))
                } else {
                    MetraError::Decode(http::describe(e))
                }
            })?;
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(MetraError::Auth(format!("HTTP {status}")));
        }
        if !status.is_success() {
            return Err(MetraError::Network(format!("HTTP {status}")));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| MetraError::Network(http::describe(e)))
    }

    pub async fn trip_updates(&self) -> Result<TripUpdates, MetraError> {
        parse_trip_updates(&self.get(TRIP_UPDATES_PATH).await?, &self.stop_id)
    }

    pub async fn alerts(&self) -> Result<Vec<MetraAlert>, MetraError> {
        parse_alerts(&self.get(ALERTS_PATH).await?)
    }
}

/// Builders for synthetic feeds, shared by this crate's tests and the mock server.
pub mod synth {
    use super::*;
    use crate::metra_proto::*;

    pub fn feed(ts: u64, entities: Vec<FeedEntity>) -> Vec<u8> {
        FeedMessage {
            header: Some(FeedHeader {
                gtfs_realtime_version: Some("2.0".into()),
                incrementality: Some(0),
                timestamp: Some(ts),
            }),
            entity: entities,
        }
        .encode_to_vec()
    }

    pub fn trip(id: &str, stop: &str, time: Option<i64>, delay: Option<i32>) -> FeedEntity {
        FeedEntity {
            id: Some(id.into()),
            trip_update: Some(TripUpdate {
                trip: Some(TripDescriptor {
                    trip_id: Some(id.into()),
                    ..Default::default()
                }),
                stop_time_update: vec![StopTimeUpdate {
                    stop_id: Some(stop.into()),
                    departure: Some(StopTimeEvent {
                        time,
                        delay,
                        uncertainty: None,
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    pub fn canceled(id: &str) -> FeedEntity {
        FeedEntity {
            id: Some(id.into()),
            trip_update: Some(TripUpdate {
                trip: Some(TripDescriptor {
                    trip_id: Some(id.into()),
                    schedule_relationship: Some(TRIP_CANCELED),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    pub fn alert(
        header: &str,
        routes: &[&str],
        stops: &[&str],
        start: u64,
        end: Option<u64>,
    ) -> FeedEntity {
        let mut sel: Vec<EntitySelector> = routes
            .iter()
            .map(|r| EntitySelector {
                route_id: Some((*r).into()),
                ..Default::default()
            })
            .collect();
        sel.extend(stops.iter().map(|s| EntitySelector {
            stop_id: Some((*s).into()),
            ..Default::default()
        }));
        FeedEntity {
            id: Some(header.into()),
            alert: Some(Alert {
                active_period: vec![TimeRange {
                    start: Some(start),
                    end,
                }],
                informed_entity: sel,
                header_text: Some(TranslatedString {
                    translation: vec![Translation {
                        text: Some(header.into()),
                        language: Some("en".into()),
                    }],
                }),
                description_text: None,
            }),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client(s: &MockServer) -> Client {
        Client::new(&crate::config::Metra {
            token: "SECRETTOKEN".into(),
            stop_id: "RAVENSWOOD".into(),
            per_direction: 3,
            refresh_s: 30,
            alerts_refresh_s: 300,
            api_url: s.uri(),
            gtfs_url: format!("{}/gtfs.zip", s.uri()),
        })
    }

    fn sample() -> Vec<u8> {
        feed(
            1_800_000_000,
            vec![
                trip("T1", "RAVENSWOOD", Some(1_800_000_300), None),
                trip("T2", "RAVENSWOOD", None, Some(360)),
                trip("OTHER", "ELSEWHERE", Some(1_800_000_400), None),
                canceled("T3"),
            ],
        )
    }

    #[test]
    fn trip_updates_keep_only_the_stop() {
        let u = parse_trip_updates(&sample(), "RAVENSWOOD").unwrap();
        assert_eq!(u.feed_time, Some(1_800_000_000));
        let ids: Vec<_> = u.trips.iter().map(|t| t.trip_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["T1", "T2", "T3"],
            "other stops dropped, cancellations kept"
        );
        assert_eq!(u.trips[0].predicted, Some(1_800_000_300));
        assert_eq!(u.trips[1].delay, Some(360));
        assert!(u.trips[2].canceled);
    }

    #[test]
    fn skipped_stop_is_flagged() {
        let mut e = trip("T9", "RAVENSWOOD", Some(5), None);
        e.trip_update.as_mut().unwrap().stop_time_update[0].schedule_relationship =
            Some(pb::STOP_SKIPPED);
        let u = parse_trip_updates(&feed(1, vec![e]), "RAVENSWOOD").unwrap();
        assert!(u.trips[0].skipped);
    }

    #[test]
    fn garbage_is_a_decode_error() {
        assert!(matches!(
            parse_trip_updates(b"\xff\xff\xff not protobuf", "X"),
            Err(MetraError::Decode(_))
        ));
        assert!(matches!(
            parse_alerts(&[0x0a, 0xff]),
            Err(MetraError::Decode(_))
        ));
    }

    #[test]
    fn alerts_decode_and_sort_newest_first() {
        let bytes = feed(
            1,
            vec![
                alert("old", &["UP-N"], &[], 100, None),
                alert("new", &["UP-N"], &["RAVENSWOOD"], 200, Some(900)),
            ],
        );
        let a = parse_alerts(&bytes).unwrap();
        assert_eq!(a[0].header, "new");
        assert_eq!(a[0].stops, vec!["RAVENSWOOD"]);
        assert!(a[0].active_at(500) && !a[0].active_at(1000) && !a[0].active_at(150));
        assert!(a[1].active_at(10_000));
    }

    #[tokio::test]
    async fn client_sends_token_and_decodes() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(TRIP_UPDATES_PATH))
            .and(query_param("api_token", "SECRETTOKEN"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(sample()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path(ALERTS_PATH))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(feed(1, vec![alert("a", &["UP-N"], &[], 1, None)])),
            )
            .mount(&s)
            .await;
        let c = client(&s);
        assert_eq!(c.trip_updates().await.unwrap().trips.len(), 3);
        assert_eq!(c.alerts().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn unauthorized_and_server_errors() {
        for (status, want_auth) in [(401, true), (403, true), (500, false)] {
            let s = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(status))
                .mount(&s)
                .await;
            let err = client(&s).trip_updates().await.unwrap_err();
            assert_eq!(
                matches!(err, MetraError::Auth(_)),
                want_auth,
                "{status}: {err:?}"
            );
            assert!(!err.to_string().contains("SECRETTOKEN"));
        }
    }

    #[tokio::test]
    async fn unreachable_error_has_no_token() {
        let s = MockServer::start().await;
        let mut c = client(&s);
        c.base = "http://127.0.0.1:1".into(); // closed port; a dropped mock's port can be reused
        let err = c.alerts().await.unwrap_err();
        assert!(matches!(err, MetraError::Network(_)), "{err:?}");
        let text = format!("{err} {err:?}");
        assert!(
            !text.contains("SECRETTOKEN") && !text.contains("api_token"),
            "{text}"
        );
    }
}
