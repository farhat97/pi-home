//! Metra static GTFS: download and cache the schedule zip, then reduce it to
//! the departures at the one configured stop (design D5). The zip is streamed
//! so a large `stop_times.txt` never sits in memory.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::http;
use crate::metra_api::MetraError;

pub const CACHE_FILE: &str = "metra-gtfs.zip";
/// Re-download the schedule at most this often.
pub const REFRESH_AFTER: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedDep {
    pub trip_id: String,
    pub route_id: String,
    pub headsign: String,
    /// GTFS `direction_id`: 0 outbound, 1 inbound for Metra.
    pub dir: u8,
    pub service_id: String,
    /// `HH:MM:SS`, hour may exceed 23.
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Calendar {
    /// Indexed with Sunday = 0.
    days: [bool; 7],
    start: String,
    end: String,
}

/// Everything the app needs about the configured stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleIndex {
    pub stop_id: String,
    pub stop_name: String,
    pub routes: HashMap<String, String>,
    pub deps: Vec<SchedDep>,
    calendar: HashMap<String, Calendar>,
    exceptions: HashMap<(String, String), u8>,
}

impl ScheduleIndex {
    /// Does `service_id` run on `date` (`YYYYMMDD`, weekday Sunday = 0)?
    pub fn runs_on(&self, service_id: &str, date: &str, weekday: i64) -> bool {
        match self
            .exceptions
            .get(&(service_id.to_owned(), date.to_owned()))
        {
            Some(1) => return true,
            Some(2) => return false,
            _ => {}
        }
        self.calendar.get(service_id).is_some_and(|c| {
            c.days[weekday as usize % 7] && c.start.as_str() <= date && date <= c.end.as_str()
        })
    }

    /// Route ids serving the stop.
    pub fn route_ids(&self) -> HashSet<&str> {
        self.deps.iter().map(|d| d.route_id.as_str()).collect()
    }

    pub fn route_name(&self, route_id: &str) -> String {
        self.routes
            .get(route_id)
            .cloned()
            .unwrap_or_else(|| route_id.to_owned())
    }

    /// Builds the index from a GTFS zip, keeping only rows for `stop_id`.
    pub fn from_zip<R: Read + Seek>(reader: R, stop_id: &str) -> Result<Self, MetraError> {
        let mut zip = zip::ZipArchive::new(reader)
            .map_err(|e| MetraError::Schedule(format!("not a valid GTFS zip: {e}")))?;

        // stops.txt: find the stop's name or fail with a stop error.
        let mut stop_name = None;
        for_each_row(&mut zip, "stops.txt", true, |h, r| {
            if r.get(h.col("stop_id")?) == Some(stop_id) {
                stop_name = Some(r.get(h.col("stop_name")?).unwrap_or(stop_id).to_owned());
            }
            Some(())
        })?;
        let stop_name = stop_name.ok_or_else(|| MetraError::Stop(stop_id.to_owned()))?;

        // stop_times pass 1: trips that stop here.
        let mut here: HashMap<String, (u32, String)> = HashMap::new();
        for_each_row(&mut zip, "stop_times.txt", true, |h, r| {
            if r.get(h.col("stop_id")?) != Some(stop_id) {
                return Some(());
            }
            let trip = r.get(h.col("trip_id")?)?.to_owned();
            let seq = r.get(h.col("stop_sequence")?)?.trim().parse().ok()?;
            let time = r
                .get(h.col("departure_time")?)
                .filter(|t| !t.trim().is_empty())
                .or_else(|| h.col("arrival_time").and_then(|i| r.get(i)))?
                .trim()
                .to_owned();
            here.insert(trip, (seq, time));
            Some(())
        })?;

        // pass 2: the last stop of each of those trips (a terminal arrival is not a departure).
        let mut last: HashMap<String, u32> = HashMap::new();
        for_each_row(&mut zip, "stop_times.txt", true, |h, r| {
            let trip = r.get(h.col("trip_id")?)?;
            if here.contains_key(trip) {
                let seq: u32 = r.get(h.col("stop_sequence")?)?.trim().parse().ok()?;
                let e = last.entry(trip.to_owned()).or_insert(0);
                *e = (*e).max(seq);
            }
            Some(())
        })?;

        // trips.txt
        let mut deps = Vec::new();
        for_each_row(&mut zip, "trips.txt", true, |h, r| {
            let trip = r.get(h.col("trip_id")?)?;
            let Some((seq, time)) = here.get(trip) else {
                return Some(());
            };
            if last.get(trip) == Some(seq) {
                return Some(());
            }
            deps.push(SchedDep {
                trip_id: trip.to_owned(),
                route_id: r.get(h.col("route_id")?)?.to_owned(),
                headsign: h
                    .col("trip_headsign")
                    .and_then(|i| r.get(i))
                    .unwrap_or("")
                    .to_owned(),
                dir: h
                    .col("direction_id")
                    .and_then(|i| r.get(i))
                    .and_then(|d| d.trim().parse().ok())
                    .unwrap_or(0),
                service_id: r.get(h.col("service_id")?)?.to_owned(),
                time: time.clone(),
            });
            Some(())
        })?;
        let services: HashSet<String> = deps.iter().map(|d| d.service_id.clone()).collect();
        let route_ids: HashSet<String> = deps.iter().map(|d| d.route_id.clone()).collect();

        let mut routes = HashMap::new();
        for_each_row(&mut zip, "routes.txt", false, |h, r| {
            let id = r.get(h.col("route_id")?)?;
            if route_ids.contains(id) {
                let name = h
                    .col("route_short_name")
                    .and_then(|i| r.get(i))
                    .filter(|n| !n.is_empty())
                    .or_else(|| h.col("route_long_name").and_then(|i| r.get(i)))
                    .unwrap_or(id);
                routes.insert(id.to_owned(), name.to_owned());
            }
            Some(())
        })?;

        let mut calendar = HashMap::new();
        for_each_row(&mut zip, "calendar.txt", false, |h, r| {
            let id = r.get(h.col("service_id")?)?;
            if !services.contains(id) {
                return Some(());
            }
            let flag = |name: &str| h.col(name).and_then(|i| r.get(i)) == Some("1");
            calendar.insert(
                id.to_owned(),
                Calendar {
                    days: [
                        flag("sunday"),
                        flag("monday"),
                        flag("tuesday"),
                        flag("wednesday"),
                        flag("thursday"),
                        flag("friday"),
                        flag("saturday"),
                    ],
                    start: r.get(h.col("start_date")?)?.to_owned(),
                    end: r.get(h.col("end_date")?)?.to_owned(),
                },
            );
            Some(())
        })?;

        let mut exceptions = HashMap::new();
        for_each_row(&mut zip, "calendar_dates.txt", false, |h, r| {
            let id = r.get(h.col("service_id")?)?;
            if services.contains(id) {
                let kind = r.get(h.col("exception_type")?)?.trim().parse().ok()?;
                exceptions.insert((id.to_owned(), r.get(h.col("date")?)?.to_owned()), kind);
            }
            Some(())
        })?;

        deps.sort_by(|a, b| a.time.cmp(&b.time).then(a.trip_id.cmp(&b.trip_id)));
        Ok(Self {
            stop_id: stop_id.to_owned(),
            stop_name,
            routes,
            deps,
            calendar,
            exceptions,
        })
    }
}

struct Header(csv::StringRecord);

impl Header {
    fn col(&self, name: &str) -> Option<usize> {
        self.0
            .iter()
            .position(|h| h.trim_start_matches('\u{feff}').trim() == name)
    }
}

/// Streams `name` from the zip, calling `f` per row. A missing optional file
/// is skipped; rows `f` rejects (returns `None`) are ignored.
fn for_each_row<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
    required: bool,
    mut f: impl FnMut(&Header, &csv::StringRecord) -> Option<()>,
) -> Result<(), MetraError> {
    let file = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) if !required => return Ok(()),
        Err(e) => return Err(MetraError::Schedule(format!("{name}: {e}"))),
    };
    // Metra pads every value with a space after the comma.
    let mut rdr = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(file);
    let header = Header(
        rdr.headers()
            .map_err(|e| MetraError::Schedule(format!("{name}: {e}")))?
            .clone(),
    );
    for rec in rdr.records() {
        let Ok(rec) = rec else { continue };
        let _ = f(&header, &rec);
    }
    Ok(())
}

/// The on-disk copy of the schedule zip and how it is refreshed.
#[derive(Debug, Clone)]
pub struct ScheduleCache {
    dir: PathBuf,
    url: String,
}

impl ScheduleCache {
    pub fn new(dir: impl Into<PathBuf>, url: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            url: url.into(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(CACHE_FILE)
    }

    pub fn needs_refresh(&self, now: SystemTime) -> bool {
        match std::fs::metadata(self.path()).and_then(|m| m.modified()) {
            Ok(t) => now.duration_since(t).is_ok_and(|age| age >= REFRESH_AFTER),
            Err(_) => true,
        }
    }

    pub fn load(&self, stop_id: &str) -> Result<ScheduleIndex, MetraError> {
        let f = File::open(self.path())
            .map_err(|e| MetraError::Schedule(format!("no cached schedule ({e})")))?;
        ScheduleIndex::from_zip(f, stop_id)
    }

    /// Downloads the zip to a temp file, checks it opens, then renames it into place.
    pub async fn download(&self) -> Result<(), MetraError> {
        let resp = http::client()
            .get(&self.url)
            .send()
            .await
            .map_err(|e| MetraError::Network(http::describe(e)))?;
        if !resp.status().is_success() {
            return Err(MetraError::Network(format!(
                "schedule HTTP {}",
                resp.status()
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| MetraError::Network(http::describe(e)))?;
        zip::ZipArchive::new(std::io::Cursor::new(&bytes))
            .map_err(|e| MetraError::Schedule(format!("downloaded file is not a zip: {e}")))?;
        let io = |e: std::io::Error| MetraError::Schedule(format!("writing cache: {e}"));
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        let tmp = self.dir.join(format!(".{CACHE_FILE}.tmp"));
        std::fs::write(&tmp, &bytes).map_err(io)?;
        std::fs::rename(&tmp, self.path()).map_err(io)
    }

    /// One scheduler step. Returns a freshly built index when there is one to
    /// use (first load, or after a successful refresh), `None` to keep the
    /// current index, and an error only when there is nothing to show.
    pub async fn update(
        &self,
        stop_id: &str,
        have_index: bool,
        now: SystemTime,
    ) -> Result<Option<ScheduleIndex>, MetraError> {
        let mut refresh_err = None;
        let mut refreshed = false;
        if self.needs_refresh(now) {
            match self.download().await {
                Ok(()) => refreshed = true,
                Err(e) => {
                    tracing::warn!("schedule refresh failed: {e}");
                    refresh_err = Some(e);
                }
            }
        }
        if !refreshed && have_index {
            return Ok(None);
        }
        match self.load(stop_id) {
            Ok(idx) => Ok(Some(idx)),
            // A stop that isn't in the schedule is an error even if we had an index before.
            Err(e @ MetraError::Stop(_)) => Err(e),
            Err(e) => Err(match refresh_err {
                Some(r) => r,
                None => e,
            }),
        }
    }
}

/// A small synthetic Metra-like feed, shared by tests and the mock server.
pub mod synth {
    use std::io::{Cursor, Write};

    pub const STOP: &str = "RAVENSWOOD";

    pub fn zip_bytes() -> Vec<u8> {
        let files: &[(&str, &str)] = &[
            (
                "agency.txt",
                "agency_id,agency_name,agency_timezone\nMETRA,Metra,America/Chicago\n",
            ),
            (
                "stops.txt",
                "stop_id,stop_name\nRAVENSWOOD,Ravenswood\nCUMBERLAND,Cumberland\nOTHER,Other\n",
            ),
            (
                "routes.txt",
                "route_id,route_short_name,route_long_name\nUP-N,UP-N,Union Pacific North\nMD-W,MD-W,Milwaukee West\n",
            ),
            (
                "trips.txt",
                "route_id,service_id,trip_id,trip_headsign,direction_id\n\
                 UP-N,WK,T1,Union Station,1\n\
                 UP-N,WK,T2,Union Station,1\n\
                 UP-N,WK,T3,Union Station,1\n\
                 UP-N,WK,T4,Kenosha,0\n\
                 UP-N,WK,T5,Kenosha,0\n\
                 UP-N,SAT,T6,Union Station,1\n\
                 UP-N,WK,T7,Ravenswood,1\n\
                 UP-N,EXC,T8,Union Station,1\n\
                 MD-W,WK,T9,Union Station,1\n",
            ),
            (
                "stop_times.txt",
                "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
                 T1,07:42:00,07:42:00,RAVENSWOOD,5\n\
                 T1,07:50:00,07:50:00,OTHER,6\n\
                 T2,08:12:00,08:12:00,RAVENSWOOD,5\n\
                 T2,08:20:00,08:20:00,OTHER,6\n\
                 T3,08:42:00,08:42:00,RAVENSWOOD,5\n\
                 T3,08:50:00,08:50:00,OTHER,6\n\
                 T4,07:55:00,07:55:00,RAVENSWOOD,5\n\
                 T4,08:05:00,08:05:00,CUMBERLAND,6\n\
                 T5,25:10:00,25:10:00,RAVENSWOOD,5\n\
                 T5,25:20:00,25:20:00,CUMBERLAND,6\n\
                 T6,09:00:00,09:00:00,RAVENSWOOD,5\n\
                 T6,09:10:00,09:10:00,OTHER,6\n\
                 T7,06:00:00,06:00:00,OTHER,1\n\
                 T7,06:10:00,06:10:00,RAVENSWOOD,2\n\
                 T8,09:30:00,09:30:00,RAVENSWOOD,5\n\
                 T8,09:40:00,09:40:00,OTHER,6\n\
                 T9,07:00:00,07:00:00,OTHER,1\n\
                 T9,07:10:00,07:10:00,OTHER,2\n",
            ),
            (
                "calendar.txt",
                "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
                 WK,1,1,1,1,1,0,0,20260101,20271231\n\
                 SAT,0,0,0,0,0,1,0,20260101,20271231\n",
            ),
            (
                "calendar_dates.txt",
                "service_id,date,exception_type\nWK,20261225,2\nEXC,20261203,1\n",
            ),
        ];
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            // Padded after each comma, like Metra's real files.
            w.write_all(body.replace(',', ", ").as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::path::Path;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn index() -> ScheduleIndex {
        ScheduleIndex::from_zip(Cursor::new(synth::zip_bytes()), synth::STOP).unwrap()
    }

    #[test]
    fn reduces_to_the_stop() {
        let i = index();
        assert_eq!(i.stop_name, "Ravenswood");
        let ids: Vec<_> = i.deps.iter().map(|d| d.trip_id.as_str()).collect();
        // T7 ends here (terminal arrival) and T9 never stops here.
        assert_eq!(ids, vec!["T1", "T4", "T2", "T3", "T6", "T8", "T5"]);
        let t1 = &i.deps[0];
        assert_eq!(
            (t1.headsign.as_str(), t1.dir, t1.time.as_str()),
            ("Union Station", 1, "07:42:00")
        );
        assert_eq!(i.route_ids().len(), 1);
        assert_eq!(i.route_name("UP-N"), "UP-N");
    }

    #[test]
    fn service_calendars_and_exceptions() {
        let i = index();
        // 2026-12-03 is a Thursday (4), 12-05 a Saturday (6), 12-06 a Sunday (0).
        assert!(i.runs_on("WK", "20261203", 4));
        assert!(!i.runs_on("WK", "20261205", 6));
        assert!(i.runs_on("SAT", "20261205", 6));
        assert!(!i.runs_on("SAT", "20261203", 4));
        assert!(!i.runs_on("WK", "20261206", 0));
        // Exceptions: WK removed on Christmas (a Friday), EXC added on a Thursday it doesn't normally run.
        assert!(!i.runs_on("WK", "20261225", 5));
        assert!(i.runs_on("EXC", "20261203", 4));
        assert!(!i.runs_on("EXC", "20261204", 5));
        assert!(!i.runs_on("NOPE", "20261203", 4));
        // Outside the calendar's date range.
        assert!(!i.runs_on("WK", "20280103", 1));
    }

    #[test]
    fn unknown_stop_and_bad_zip() {
        let err = ScheduleIndex::from_zip(Cursor::new(synth::zip_bytes()), "NOWHERE").unwrap_err();
        assert_eq!(err, MetraError::Stop("NOWHERE".into()));
        let err = ScheduleIndex::from_zip(Cursor::new(b"junk".to_vec()), "X").unwrap_err();
        assert!(matches!(err, MetraError::Schedule(_)));
    }

    fn cache(dir: &Path, url: &str) -> ScheduleCache {
        ScheduleCache::new(dir, url)
    }

    #[tokio::test]
    async fn first_start_downloads_caches_and_loads() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(synth::zip_bytes()))
            .expect(1)
            .mount(&s)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let c = cache(dir.path(), &s.uri());
        assert!(c.needs_refresh(SystemTime::now()));
        let idx = c
            .update(synth::STOP, false, SystemTime::now())
            .await
            .unwrap();
        assert_eq!(idx.unwrap().stop_name, "Ravenswood");
        assert!(c.path().exists());
        assert!(!c.needs_refresh(SystemTime::now()));
        // A second step within a day downloads nothing and keeps the index.
        assert_eq!(
            c.update(synth::STOP, true, SystemTime::now())
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn failed_refresh_keeps_using_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CACHE_FILE), synth::zip_bytes()).unwrap();
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&s)
            .await;
        let c = cache(dir.path(), &s.uri());
        let later = SystemTime::now() + Duration::from_secs(2 * 24 * 3600);
        assert!(c.needs_refresh(later));
        // Already have an index: keep it, no error shown.
        assert_eq!(c.update(synth::STOP, true, later).await.unwrap(), None);
        // Fresh start with a stale cache: load the cached copy.
        let idx = c.update(synth::STOP, false, later).await.unwrap();
        assert!(idx.is_some());
        // The cache was not damaged by the failed refresh.
        assert!(c.load(synth::STOP).is_ok());
    }

    #[tokio::test]
    async fn no_cache_and_no_network_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let c = cache(dir.path(), "http://127.0.0.1:1/gtfs.zip");
        let err = c
            .update(synth::STOP, false, SystemTime::now())
            .await
            .unwrap_err();
        assert!(matches!(err, MetraError::Network(_)), "{err:?}");
        assert!(!c.path().exists());
    }

    #[tokio::test]
    async fn corrupt_download_is_rejected_and_cache_survives() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CACHE_FILE), synth::zip_bytes()).unwrap();
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"<html>nope".to_vec()))
            .mount(&s)
            .await;
        let c = cache(dir.path(), &s.uri());
        let err = c.download().await.unwrap_err();
        assert!(matches!(err, MetraError::Schedule(_)));
        assert!(c.load(synth::STOP).is_ok());
    }
}
