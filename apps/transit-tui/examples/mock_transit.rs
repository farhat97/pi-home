//! Fake CTA and Metra APIs for developing the app without keys or a Pi.
//!
//!     cargo run -p transit-tui --example mock_transit            # http://127.0.0.1:8054
//!     cargo run -p transit-tui --example mock_transit -- 9000    # other port
//!
//! It writes a ready-to-use config (mode 0600) and prints the command to run
//! the app against it:
//!
//!     cargo run -p transit-tui -- --config <printed path>
//!
//! Arrival times move with the clock so the countdown is visible. Stop the
//! mock with Ctrl-C to see the stale screens; start it again to watch both
//! screens recover. The API key is `dev-key`, the Metra token `dev-token`.

use std::io::{Cursor, Write};
use std::os::unix::fs::PermissionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use transit_tui::metra_api::synth as feed;
use transit_tui::timefmt::{chicago_offset_at_utc, civil_from_days};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Zone-less `YYYY-MM-DDTHH:MM:SS` as the CTA API writes it (Chicago local).
fn cta_stamp(unix: i64) -> String {
    let local = unix + chicago_offset_at_utc(unix);
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let s = local.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

struct Arrivals;

impl Respond for Arrivals {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let t = now();
        // (route, destination, trDr, seconds away, approaching, delayed, scheduled)
        let rows = [
            ("Red", "Howard", "1", 45, true, false, false),
            ("Red", "Howard", "1", 11 * 60, false, false, true),
            ("Red", "95th/Dan Ryan", "5", 4 * 60, false, true, false),
            ("Brn", "Kimball", "1", 7 * 60, false, false, false),
            ("Brn", "Loop", "5", 13 * 60, false, false, false),
            ("P", "Linden", "1", 9 * 60, false, false, false),
        ];
        let eta: Vec<_> = rows
            .iter()
            .map(|(rt, dest, dr, secs, app, dly, sch)| {
                json!({"staId":"41320","staNm":"Belmont","rt":rt,"destNm":dest,"trDr":dr,
                       "prdt":cta_stamp(t),"arrT":cta_stamp(t + secs),
                       "isApp":if *app {"1"} else {"0"},"isDly":if *dly {"1"} else {"0"},
                       "isSch":if *sch {"1"} else {"0"},"isFlt":"0"})
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(
            json!({"ctatt":{"tmst":cta_stamp(t),"errCd":"0","errNm":null,"eta":eta}}),
        )
    }
}

/// `HH:MM:SS` Chicago local for `unix`.
fn hms(unix: i64) -> String {
    let s = (unix + chicago_offset_at_utc(unix)).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// A GTFS zip whose departures are a few minutes from now, every day.
fn gtfs_zip(t: i64) -> Vec<u8> {
    let inbound = [4, 18, 35];
    let outbound = [11, 40];
    let mut trips = String::from("route_id,service_id,trip_id,trip_headsign,direction_id\n");
    let mut times = String::from("trip_id,arrival_time,departure_time,stop_id,stop_sequence\n");
    for (i, m) in inbound.iter().enumerate() {
        trips += &format!("UP-N,ALL,I{i},Union Station,1\n");
        times += &format!(
            "I{i},{0},{0},RAVENSWOOD,5\nI{i},{0},{0},OTHER,6\n",
            hms(t + m * 60)
        );
    }
    for (i, m) in outbound.iter().enumerate() {
        trips += &format!("UP-N,ALL,O{i},Kenosha,0\n");
        times += &format!(
            "O{i},{0},{0},RAVENSWOOD,5\nO{i},{0},{0},OTHER,6\n",
            hms(t + m * 60)
        );
    }
    let files = [
        ("stops.txt", "stop_id,stop_name\nRAVENSWOOD,Ravenswood\nOTHER,Other\n".to_owned()),
        ("routes.txt", "route_id,route_short_name,route_long_name\nUP-N,UP-N,Union Pacific North\n".to_owned()),
        ("trips.txt", trips),
        ("stop_times.txt", times),
        (
            "calendar.txt",
            "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
             ALL,1,1,1,1,1,1,1,20200101,20991231\n"
                .to_owned(),
        ),
    ];
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in files {
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(body.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

struct TripUpdates;

impl Respond for TripUpdates {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let t = now();
        // I0 is 6 minutes late, I1 is on schedule (no update), I2 is canceled.
        let late = feed::trip("I0", "RAVENSWOOD", Some(t + 10 * 60), None);
        let delay = feed::trip("O0", "RAVENSWOOD", None, Some(120));
        let bytes = feed::feed(t as u64, vec![late, delay, feed::canceled("I2")]);
        ResponseTemplate::new(200).set_body_bytes(bytes)
    }
}

struct Alerts;

impl Respond for Alerts {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let t = now() as u64;
        let bytes = feed::feed(
            t,
            vec![feed::alert(
                "Inbound trains delayed, signal problem near Clybourn",
                &["UP-N"],
                &[],
                t - 600,
                None,
            )],
        );
        ResponseTemplate::new(200).set_body_bytes(bytes)
    }
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(8054);
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).expect("bind port");
    let server = MockServer::builder().listener(listener).start().await;
    let base = server.uri();

    Mock::given(method("GET"))
        .and(path("/arrivals"))
        .and(query_param("key", "dev-key"))
        .respond_with(Arrivals)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/alerts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"CTAAlerts":{"ErrorCode":"0","ErrorMessage":null,"Alert":[
            {"Headline":"Red Line: minor delays near Jackson","SeverityScore":"20",
             "ImpactedService":{"Service":{"ServiceType":"R","ServiceId":"Red"}}}]}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(transit_tui::metra_api::TRIP_UPDATES_PATH))
        .and(query_param("api_token", "dev-token"))
        .respond_with(TripUpdates)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(transit_tui::metra_api::ALERTS_PATH))
        .respond_with(Alerts)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gtfs.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(gtfs_zip(now())))
        .mount(&server)
        .await;

    let dir = std::env::temp_dir().join("transit-tui-mock");
    std::fs::create_dir_all(&dir).unwrap();
    let cfg_path = dir.join("transit-tui.toml");
    std::fs::write(
        &cfg_path,
        format!(
            "switch_s = 10\nstate_dir = \"{dir}\"\ncache_dir = \"{dir}/cache\"\n\n\
             [cta]\nkey = \"dev-key\"\nstation = \"41320\"\nrefresh_s = 15\n\
             arrivals_url = \"{base}/arrivals\"\nalerts_url = \"{base}/alerts\"\n\n\
             [metra]\ntoken = \"dev-token\"\nstop_id = \"RAVENSWOOD\"\nrefresh_s = 15\n\
             api_url = \"{base}\"\ngtfs_url = \"{base}/gtfs.zip\"\n",
            dir = dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&cfg_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    // The schedule above is relative to now: drop any cached copy from an earlier run.
    let _ = std::fs::remove_file(dir.join("cache").join(transit_tui::gtfs::CACHE_FILE));

    println!("mock CTA + Metra APIs on {base}");
    println!(
        "run the app:  cargo run -p transit-tui -- --config {}",
        cfg_path.display()
    );
    println!("Ctrl-C to stop");
    std::future::pending::<()>().await;
}
