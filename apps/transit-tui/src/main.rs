use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, bail};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use pihome_ui::{Indicator, StateDir, Theme};
use tokio::sync::Notify;
use transit_tui::alternator::{Alternator, Screen};
use transit_tui::config::{Config, DEFAULT_CONFIG_PATH, permission_warning};
use transit_tui::cta_api;
use transit_tui::cta_model::{CtaModel, CtaUpdate};
use transit_tui::gtfs::ScheduleCache;
use transit_tui::metra_api;
use transit_tui::metra_model::{MetraModel, MetraUpdate};
use transit_tui::view::{self, Context};

/// Redraw often enough that the rotation countdown ticks smoothly.
const FRAME: Duration = Duration::from_millis(250);
/// How often to check whether the Metra schedule needs refreshing, and how
/// soon to retry while there is no usable schedule.
const SCHEDULE_CHECK: Duration = Duration::from_secs(3600);
const SCHEDULE_RETRY: Duration = Duration::from_secs(60);

enum Msg {
    Cta(CtaUpdate),
    Metra(MetraUpdate),
}

fn main() -> anyhow::Result<()> {
    let config_path = config_path()?;
    let cfg = Config::load(&config_path)?;
    let dir = StateDir::new(&cfg.state_dir);
    init_logging(&dir);

    if let Some(w) = permission_warning(&config_path) {
        // Before the TUI takes the screen, so it's visible when run by hand.
        eprintln!("warning: {w}");
        tracing::warn!("{w}");
    }
    tracing::info!(
        config = %config_path.display(),
        cta = cfg.cta.is_some(),
        metra = cfg.metra.is_some(),
        "starting"
    );

    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(Notify::new());
    let poller = {
        let (cfg, stop) = (cfg.clone(), stop.clone());
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(run_pollers(cfg, tx, stop))
        })
    };

    let result = run(&cfg, &dir, &rx);

    stop.notify_one(); // a stored permit, so it is never missed
    let _ = poller.join();
    result
}

fn run(cfg: &Config, dir: &StateDir, rx: &mpsc::Receiver<Msg>) -> anyhow::Result<()> {
    let theme = Theme::detect();
    let start = Instant::now();
    let mut screens = Vec::new();
    let mut cta = cfg.cta.as_ref().map(|c| CtaModel::new(c.per_direction));
    let mut metra = cfg
        .metra
        .as_ref()
        .map(|m| MetraModel::new(&m.stop_id, m.per_direction));
    if cta.is_some() {
        screens.push(Screen::Cta);
    }
    if metra.is_some() {
        screens.push(Screen::Metra);
    }
    let alt = Alternator::new(screens, cfg.switch(), start);
    let cta_refresh = cfg
        .cta
        .as_ref()
        .map_or(Duration::from_secs(30), |c| c.refresh());
    let metra_refresh = cfg
        .metra
        .as_ref()
        .map_or(Duration::from_secs(30), |m| m.refresh());

    let mut terminal = ratatui::init();
    let result = (|| -> anyhow::Result<()> {
        loop {
            let now = Instant::now();
            while let Ok(msg) = rx.try_recv() {
                match (msg, cta.as_mut(), metra.as_mut()) {
                    (Msg::Cta(u), Some(m), _) => m.apply(u, now),
                    (Msg::Metra(u), _, Some(m)) => m.apply(u, now),
                    _ => {}
                }
            }
            let wall_time = SystemTime::now();
            let wall = wall_time
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let title = alt.title(now);
            let screen = alt.active(now);
            let cx = Context {
                theme: &theme,
                indicator: Indicator::read(dir, wall_time),
                now,
                wall,
                title: &title,
                refresh: if screen == Screen::Cta {
                    cta_refresh
                } else {
                    metra_refresh
                },
            };
            terminal.draw(|f| match (screen, cta.as_ref(), metra.as_ref()) {
                (Screen::Cta, Some(m), _) => {
                    let station = cfg.cta.as_ref().map_or("", |c| c.station.as_str());
                    view::draw_cta(f, m, station, &cx)
                }
                (Screen::Metra, _, Some(m)) => view::draw_metra(f, m, &cx),
                _ => {}
            })?;

            if event::poll(FRAME)?
                && let Event::Key(k) = event::read()?
                && k.kind == KeyEventKind::Press
                && (k.code == KeyCode::Char('q')
                    || (k.code == KeyCode::Char('c')
                        && k.modifiers.contains(KeyModifiers::CONTROL)))
            {
                return Ok(());
            }
        }
    })();
    ratatui::restore();
    result
}

/// One task per data source, so a slow or failing one never delays another.
async fn run_pollers(cfg: Config, tx: mpsc::Sender<Msg>, stop: Arc<Notify>) {
    let mut tasks = Vec::new();
    if let Some(c) = &cfg.cta {
        let client = cta_api::Client::new(c);
        let (every, alerts_every) = (c.refresh(), c.alerts_refresh());
        {
            let (client, tx) = (client.clone(), tx.clone());
            tasks.push(tokio::spawn(async move {
                poll_loop(every, || async {
                    tx.send(Msg::Cta(CtaUpdate::Arrivals(client.arrivals().await)))
                        .is_ok()
                })
                .await
            }));
        }
        let tx = tx.clone();
        tasks.push(tokio::spawn(async move {
            poll_loop(alerts_every, || async {
                tx.send(Msg::Cta(CtaUpdate::Alerts(client.alerts().await)))
                    .is_ok()
            })
            .await
        }));
    }
    if let Some(m) = &cfg.metra {
        let client = metra_api::Client::new(m);
        let (every, alerts_every) = (m.refresh(), m.alerts_refresh());
        {
            let (client, tx) = (client.clone(), tx.clone());
            tasks.push(tokio::spawn(async move {
                let last = std::sync::Mutex::new(None);
                poll_loop(every, || async {
                    let r = client.trip_updates().await;
                    log_failure("metra trip updates", &last, &r);
                    tx.send(Msg::Metra(MetraUpdate::Updates(r))).is_ok()
                })
                .await
            }));
        }
        {
            let tx = tx.clone();
            tasks.push(tokio::spawn(async move {
                let last = std::sync::Mutex::new(None);
                poll_loop(alerts_every, || async {
                    let r = client.alerts().await;
                    log_failure("metra alerts", &last, &r);
                    tx.send(Msg::Metra(MetraUpdate::Alerts(r))).is_ok()
                })
                .await
            }));
        }
        let cache = ScheduleCache::new(&cfg.cache_dir, &m.gtfs_url);
        let (stop_id, tx) = (m.stop_id.clone(), tx.clone());
        tasks.push(tokio::spawn(async move {
            let mut have_index = false;
            loop {
                let result = cache.update(&stop_id, have_index, SystemTime::now()).await;
                let wait = match &result {
                    Ok(Some(_)) => {
                        have_index = true;
                        SCHEDULE_CHECK
                    }
                    Ok(None) => SCHEDULE_CHECK,
                    Err(e) => {
                        tracing::warn!("schedule: {e}");
                        have_index = false;
                        SCHEDULE_RETRY
                    }
                };
                if tx.send(Msg::Metra(MetraUpdate::Schedule(result))).is_err() {
                    break;
                }
                tokio::time::sleep(wait).await;
            }
        }));
    }
    stop.notified().await;
    for t in tasks {
        t.abort();
    }
}

/// Logs a failed poll once per distinct error (not every 30 s). The error
/// text never contains the URL or the key (see `http::describe`).
fn log_failure<T>(
    what: &str,
    last: &std::sync::Mutex<Option<String>>,
    r: &Result<T, metra_api::MetraError>,
) {
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    match r {
        Ok(_) => {
            if last.take().is_some() {
                tracing::info!("{what}: recovered");
            }
        }
        Err(e) => {
            let msg = e.to_string();
            if last.as_deref() != Some(msg.as_str()) {
                tracing::warn!("{what}: {msg}");
                *last = Some(msg);
            }
        }
    }
}

/// Runs `poll` now and then every `every`, until it reports the UI is gone.
/// (`run_pollers` aborts the task on shutdown.)
async fn poll_loop<F, Fut>(every: Duration, mut poll: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    loop {
        if !poll().await {
            break;
        }
        tokio::time::sleep(every).await;
    }
}

/// Logs go to a file because the terminal belongs to the UI.
/// `TRANSIT_TUI_LOG` overrides the default `<state_dir>/transit-tui.log`.
fn init_logging(dir: &StateDir) {
    let path = std::env::var_os("TRANSIT_TUI_LOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.base().join("transit-tui.log"));
    let file = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))
        .and_then(|()| std::fs::File::create(&path));
    match file {
        Ok(file) => tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .init(),
        Err(e) => eprintln!(
            "warning: logging disabled, cannot open {}: {e}",
            path.display()
        ),
    }
}

fn config_path() -> anyhow::Result<PathBuf> {
    let mut args = std::env::args().skip(1);
    let path = match (args.next().as_deref(), args.next()) {
        (None, _) => PathBuf::from(DEFAULT_CONFIG_PATH),
        (Some("--config" | "-c"), Some(p)) => p.into(),
        (Some("--help" | "-h"), _) => {
            println!("usage: transit-tui [--config PATH]  (default {DEFAULT_CONFIG_PATH})");
            println!("keys: q or Ctrl-C quits");
            std::process::exit(0);
        }
        _ => bail!("usage: transit-tui [--config PATH]"),
    };
    std::fs::metadata(&path).with_context(|| format!("config {}", path.display()))?;
    Ok(path)
}
