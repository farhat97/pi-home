//! The shipped example config is valid once its placeholders are filled in,
//! and leaves the app refusing to start until they are.

use transit_tui::config::Config;

fn example() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../deploy/transit-tui.example.toml"
    ))
    .expect("deploy/transit-tui.example.toml")
}

#[test]
fn placeholders_must_be_filled() {
    let err = Config::parse(&example()).unwrap_err();
    assert!(err.to_string().contains("key is required"), "{err}");
}

#[test]
fn valid_with_keys() {
    let filled = example()
        .replace("key = \"\"", "key = \"k\"")
        .replace("token = \"\"", "token = \"t\"");
    let cfg = Config::parse(&filled).unwrap();
    assert!(cfg.cta.is_some() && cfg.metra.is_some());
    assert_eq!(cfg.switch_s, 20);
    assert_eq!(cfg.cache_dir.to_str(), Some("/var/cache/pihome"));
}

#[test]
fn each_section_can_be_dropped() {
    let filled = example()
        .replace("key = \"\"", "key = \"k\"")
        .replace("token = \"\"", "token = \"t\"");
    let cta_only = filled.split("[metra]").next().unwrap();
    let cfg = Config::parse(cta_only).unwrap();
    assert!(cfg.cta.is_some() && cfg.metra.is_none());
}
