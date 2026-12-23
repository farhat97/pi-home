//! App configuration, loaded from TOML.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::Deserialize;

pub const DEFAULT_CONFIG_PATH: &str = "/etc/pihome/transit-tui.toml";
/// Arrival and trip-update polls never go faster than this (API daily limits).
pub const MIN_REFRESH_S: u64 = 15;

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub cta: Option<Cta>,
    #[serde(default)]
    pub metra: Option<Metra>,
    /// Seconds each screen stays up when both agencies are configured.
    #[serde(default = "default_switch")]
    pub switch_s: u64,
    /// Rotator contract directory (state.json), also where the log goes.
    #[serde(default = "default_state_dir")]
    pub state_dir: PathBuf,
    /// Where the Metra static GTFS download is cached.
    #[serde(default = "default_cache_dir")]
    pub cache_dir: PathBuf,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cta {
    /// CTA Train Tracker API key.
    #[serde(default)]
    pub key: String,
    /// Station (parent stop) id, the API's `mapid`, e.g. 41320.
    #[serde(default)]
    pub station: String,
    #[serde(default = "default_cta_per_direction")]
    pub per_direction: usize,
    #[serde(default = "default_refresh")]
    pub refresh_s: u64,
    #[serde(default = "default_alerts_refresh")]
    pub alerts_refresh_s: u64,
    #[serde(default = "default_cta_arrivals_url")]
    pub arrivals_url: String,
    #[serde(default = "default_cta_alerts_url")]
    pub alerts_url: String,
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metra {
    /// Metra GTFS-realtime API token.
    #[serde(default)]
    pub token: String,
    /// GTFS stop id, e.g. RAVENSWOOD.
    #[serde(default)]
    pub stop_id: String,
    #[serde(default = "default_metra_per_direction")]
    pub per_direction: usize,
    #[serde(default = "default_refresh")]
    pub refresh_s: u64,
    #[serde(default = "default_alerts_refresh")]
    pub alerts_refresh_s: u64,
    /// Realtime API base (unconfirmed; see design.md D4).
    #[serde(default = "default_metra_api_url")]
    pub api_url: String,
    /// Static GTFS zip.
    #[serde(default = "default_metra_gtfs_url")]
    pub gtfs_url: String,
}

fn default_switch() -> u64 {
    20
}
fn default_state_dir() -> PathBuf {
    pihome_ui::contract::DEFAULT_STATE_DIR.into()
}
fn default_cache_dir() -> PathBuf {
    "/var/cache/pihome".into()
}
fn default_cta_per_direction() -> usize {
    2
}
fn default_metra_per_direction() -> usize {
    3
}
fn default_refresh() -> u64 {
    30
}
fn default_alerts_refresh() -> u64 {
    300
}
fn default_cta_arrivals_url() -> String {
    "https://lapi.transitchicago.com/api/1.0/ttarrivals.aspx".into()
}
fn default_cta_alerts_url() -> String {
    "https://lapi.transitchicago.com/api/1.0/alerts.aspx".into()
}
fn default_metra_api_url() -> String {
    "https://gtfspublic.metrarr.com".into()
}
fn default_metra_gtfs_url() -> String {
    "https://schedules.metrarail.com/gtfs/schedule.zip".into()
}

fn redact(s: &str) -> &'static str {
    if s.is_empty() {
        "<unset>"
    } else {
        "<redacted>"
    }
}

impl fmt::Debug for Cta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cta")
            .field("key", &redact(&self.key))
            .field("station", &self.station)
            .field("per_direction", &self.per_direction)
            .field("refresh_s", &self.refresh_s)
            .field("alerts_refresh_s", &self.alerts_refresh_s)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Metra {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Metra")
            .field("token", &redact(&self.token))
            .field("stop_id", &self.stop_id)
            .field("per_direction", &self.per_direction)
            .field("refresh_s", &self.refresh_s)
            .field("alerts_refresh_s", &self.alerts_refresh_s)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("cta", &self.cta)
            .field("metra", &self.metra)
            .field("switch_s", &self.switch_s)
            .finish_non_exhaustive()
    }
}

impl Cta {
    pub fn refresh(&self) -> Duration {
        Duration::from_secs(self.refresh_s)
    }
    pub fn alerts_refresh(&self) -> Duration {
        Duration::from_secs(self.alerts_refresh_s)
    }
}

impl Metra {
    pub fn refresh(&self) -> Duration {
        Duration::from_secs(self.refresh_s)
    }
    pub fn alerts_refresh(&self) -> Duration {
        Duration::from_secs(self.alerts_refresh_s)
    }
}

impl Config {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let cfg: Self = toml::from_str(text)?;
        if cfg.cta.is_none() && cfg.metra.is_none() {
            bail!("configure at least one of [cta] or [metra]");
        }
        if cfg.switch_s == 0 {
            bail!("switch_s must be at least 1");
        }
        if let Some(c) = &cfg.cta {
            if c.key.trim().is_empty() {
                bail!("[cta] key is required (CTA Train Tracker API key)");
            }
            if c.station.trim().is_empty() {
                bail!("[cta] station is required (the station's mapid)");
            }
            if c.refresh_s < MIN_REFRESH_S {
                bail!("[cta] refresh_s must be at least {MIN_REFRESH_S}");
            }
            if c.alerts_refresh_s == 0 || c.per_direction == 0 {
                bail!("[cta] alerts_refresh_s and per_direction must be at least 1");
            }
        }
        if let Some(m) = &cfg.metra {
            if m.token.trim().is_empty() {
                bail!("[metra] token is required (Metra GTFS-realtime API token)");
            }
            if m.stop_id.trim().is_empty() {
                bail!("[metra] stop_id is required (GTFS stop id)");
            }
            if m.refresh_s < MIN_REFRESH_S {
                bail!("[metra] refresh_s must be at least {MIN_REFRESH_S}");
            }
            if m.alerts_refresh_s == 0 || m.per_direction == 0 {
                bail!("[metra] alerts_refresh_s and per_direction must be at least 1");
            }
        }
        Ok(cfg)
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn switch(&self) -> Duration {
        Duration::from_secs(self.switch_s)
    }
}

/// A warning if `path` (which holds API keys) is readable by group or others.
/// `None` when permissions are tight or the file can't be inspected.
pub fn permission_warning(path: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode();
    (mode & 0o044 != 0).then(|| {
        format!(
            "{} is readable by other users (mode {:o}); it holds API keys, run: chmod 600 {}",
            path.display(),
            mode & 0o777,
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const CTA: &str = "[cta]\nkey = \"k\"\nstation = \"41320\"\n";
    const METRA: &str = "[metra]\ntoken = \"t\"\nstop_id = \"RAVENSWOOD\"\n";

    #[test]
    fn cta_defaults() {
        let cfg = Config::parse(CTA).unwrap();
        let c = cfg.cta.clone().unwrap();
        assert_eq!(c.per_direction, 2);
        assert_eq!(c.refresh(), Duration::from_secs(30));
        assert_eq!(c.alerts_refresh(), Duration::from_secs(300));
        assert!(cfg.metra.is_none());
        assert_eq!(cfg.switch(), Duration::from_secs(20));
        assert_eq!(cfg.state_dir, PathBuf::from("/run/pihome"));
    }

    #[test]
    fn both_agencies() {
        let cfg = Config::parse(&format!("switch_s = 10\n{CTA}{METRA}")).unwrap();
        assert!(cfg.cta.is_some());
        assert_eq!(cfg.metra.as_ref().unwrap().per_direction, 3);
        assert_eq!(cfg.switch_s, 10);
    }

    #[test]
    fn only_metra() {
        let cfg = Config::parse(METRA).unwrap();
        assert!(cfg.cta.is_none() && cfg.metra.is_some());
    }

    #[test]
    fn missing_key_in_present_section() {
        let err = Config::parse("[cta]\nstation = \"41320\"\n").unwrap_err();
        assert!(err.to_string().contains("[cta] key is required"), "{err}");
        let err = Config::parse("[metra]\nstop_id = \"X\"\n").unwrap_err();
        assert!(err.to_string().contains("[metra] token"), "{err}");
    }

    #[test]
    fn missing_station_or_stop() {
        assert!(Config::parse("[cta]\nkey = \"k\"\n").is_err());
        assert!(Config::parse("[metra]\ntoken = \"t\"\n").is_err());
    }

    #[test]
    fn nothing_configured() {
        let err = Config::parse("switch_s = 5").unwrap_err();
        assert!(err.to_string().contains("at least one of"), "{err}");
        assert!(Config::parse("").is_err());
    }

    #[test]
    fn interval_floor() {
        let err = Config::parse(&format!("{CTA}refresh_s = 5\n")).unwrap_err();
        assert!(err.to_string().contains("refresh_s"), "{err}");
        let err = Config::parse(&format!("{METRA}refresh_s = 14\n")).unwrap_err();
        assert!(err.to_string().contains("[metra] refresh_s"), "{err}");
        assert!(Config::parse(&format!("{CTA}refresh_s = 15\n")).is_ok());
    }

    #[test]
    fn rejects_unknown_and_bad_values() {
        for bad in [
            format!("{CTA}keyy = \"typo\"\n"),
            format!("switch_s = 0\n{CTA}"),
            format!("typo = 1\n{CTA}"),
        ] {
            assert!(Config::parse(&bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn debug_hides_secrets() {
        let cfg = Config::parse(
            "[cta]\nkey = \"SECRETKEY\"\nstation = \"1\"\n[metra]\ntoken = \"SECRETTOKEN\"\nstop_id = \"X\"\n",
        )
        .unwrap();
        let dbg = format!("{cfg:?}");
        assert!(
            !dbg.contains("SECRETKEY") && !dbg.contains("SECRETTOKEN"),
            "{dbg}"
        );
        assert!(dbg.contains("<redacted>"));
    }

    #[test]
    fn warns_when_readable_by_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transit-tui.toml");
        std::fs::write(&path, CTA).unwrap();

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(permission_warning(&path), None);

        for mode in [0o644, 0o640, 0o604] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            let w = permission_warning(&path).expect("warning");
            assert!(w.contains(&path.display().to_string()), "{w}");
        }
        assert_eq!(permission_warning(&dir.path().join("missing")), None);
    }
}
