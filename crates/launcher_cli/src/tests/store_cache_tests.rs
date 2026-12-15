//! store_cache — what each mode is allowed to leave behind. The wipe is the whole
//! mechanism, so every mode is asserted against a populated store, not just the happy one.

use super::*;
use crate::testutil::scratch;
use std::fs;
use std::path::{Path, PathBuf};

/// A project whose `.sstore` carries one entry of every kind the modes discriminate.
/// `tag` must be unique per test: `scratch` keys the dir by pid+tag, so a shared tag is a
/// shared store and these tests run concurrently.
fn populated_store(tag: &str) -> PathBuf {
    let project = scratch(tag);
    let store = project.join(".sstore");
    for ns in ["frontend", "glue-synth", "techmap", "bind", "oracle"] {
        let d = store.join("actions").join(ns);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("memo.json"), "{}").unwrap();
    }
    // a content-addressed gen dir + the hdl memos live at the store ROOT
    for top in ["deadbeef00", "hdl-canon", "hdl-memo"] {
        fs::create_dir_all(store.join(top)).unwrap();
        fs::write(store.join(top).join("x"), "x").unwrap();
    }
    project
}

fn exists(project: &Path, rel: &str) -> bool {
    project.join(".sstore").join(rel).exists()
}

#[test]
fn full_clears_nothing() {
    let p = populated_store("cache-full");
    assert_eq!(CacheMode::Full.apply(&p).unwrap(), Vec::<String>::new());
    assert!(exists(&p, "actions/frontend"));
    assert!(exists(&p, "deadbeef00"));
    fs::remove_dir_all(&p).ok();
}

#[test]
fn glue_keeps_the_gen_store() {
    let p = populated_store("cache-glue");
    let cleared = CacheMode::Glue.apply(&p).unwrap();
    assert_eq!(cleared, vec!["actions/frontend", "actions/glue-synth"]);
    assert!(!exists(&p, "actions/frontend"));
    assert!(!exists(&p, "actions/glue-synth"));
    // the point of the mode: cached partitions still serve
    assert!(exists(&p, "deadbeef00"));
    assert!(exists(&p, "actions/techmap"));
    fs::remove_dir_all(&p).ok();
}

#[test]
fn none_is_cold_but_keeps_oracle_readings() {
    let p = populated_store("cache-none");
    let cleared = CacheMode::None.apply(&p).unwrap();
    assert!(!exists(&p, "deadbeef00"), "gen store must not survive cold");
    assert!(!exists(&p, "hdl-canon"));
    assert!(!exists(&p, "hdl-memo"));
    assert!(!exists(&p, "actions/frontend"));
    assert!(!exists(&p, "actions/techmap"));
    assert!(!exists(&p, "actions/bind"));
    // measurement data, not build cache
    assert!(exists(&p, "actions/oracle/memo.json"));
    assert!(!cleared.contains(&"actions/oracle".to_string()));
    fs::remove_dir_all(&p).ok();
}

/// An unlisted namespace must be cleared by DEFAULT — a cache someone forgets to add here
/// would otherwise make a "cold" row quietly warm.
#[test]
fn cold_clears_namespaces_the_table_never_heard_of() {
    let p = populated_store("cache-none-future");
    fs::create_dir_all(p.join(".sstore/actions/some-future-cache")).unwrap();
    CacheMode::None.apply(&p).unwrap();
    assert!(!exists(&p, "actions/some-future-cache"));
    fs::remove_dir_all(&p).ok();
}

/// Nothing to serve is what every mode asked for — not a failure, and not a silent one
/// either: it reports an empty clear list.
#[test]
fn absent_store_is_already_cold() {
    let p = scratch("store-cache-empty");
    assert_eq!(CacheMode::None.apply(&p).unwrap(), Vec::<String>::new());
    fs::remove_dir_all(&p).ok();
}

#[test]
fn labels_are_byte_stable() {
    assert_eq!(CacheMode::Full.as_str(), "full");
    assert_eq!(CacheMode::Glue.as_str(), "glue");
    assert_eq!(CacheMode::None.as_str(), "none");
}

/// The GUI renders the enum from this; a variant missing from the schema is a knob the
/// viewer cannot offer.
#[test]
fn schema_lists_every_mode() {
    let d = describe();
    let values = d["kind"]["enum"]["values"].as_array().unwrap().clone();
    assert_eq!(values, vec!["full", "glue", "none"]);
    assert_eq!(d["kind"]["enum"]["default"], "full");
    assert_eq!(d["keyed"], "recorded");
}
