//! The shipped example configs agree with each other.

use pihome_rotator::config::Config;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy");

#[test]
fn example_rotator_config_parses_and_matches_apps_file() {
    let cfg = Config::load(&std::path::Path::new(ROOT).join("rotator.example.toml")).unwrap();
    let apps = std::fs::read_to_string(std::path::Path::new(ROOT).join("apps.example")).unwrap();
    let listed: Vec<&str> = apps
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(!cfg.apps.is_empty());
    for app in &cfg.apps {
        assert!(
            listed.contains(&app.window()),
            "{} is rotated but not started by deploy/apps.example",
            app.name
        );
    }
    let names: Vec<_> = cfg.apps.iter().map(|a| a.name.as_str()).collect();
    assert!(
        names.contains(&"pihole-tui") && names.contains(&"transit-tui"),
        "{names:?}"
    );
    assert_eq!(
        cfg.dwell(names.iter().position(|n| *n == "transit-tui").unwrap())
            .as_secs(),
        90
    );
}
