use super::*;
use crate::testutil::scratch;

#[test]
fn device_drops_the_speed_grade() {
    assert_eq!(device("xc7k480tffg1156-2"), "xc7k480tffg1156");
    assert_eq!(device("xc7k480tffg1156-2L"), "xc7k480tffg1156");
    assert_eq!(device("xc7a50tcpg236-1"), "xc7a50tcpg236");
}

#[test]
fn every_device_needs_its_package_and_the_error_names_the_install() {
    let home = ShortshiftHome { root: scratch("chipdb-home") };
    assert!(require_in(&home, "xc7a50tcpg236-1", Family::Legacy).unwrap_err().contains("chipdb install xc7a50tcpg236-1"));
    assert!(is_study_device("xc7a35tcpg236-1") && !is_study_device("xc7k480tffg1156-2"));
    let err = require_in(&home, "xc7k480tffg1156-2", Family::Legacy).unwrap_err();
    assert!(err.contains("shortshift chipdb install xc7k480tffg1156-2"), "{err}");
    fs::create_dir_all(dir(&home)).unwrap();
    fs::write(dir(&home).join("xc7k480tffg1156.bin"), "db").unwrap();
    fs::write(dir(&home).join("xc7k480tffg1156.sha256"), "abc\n").unwrap();
    assert_eq!(require_in(&home, "xc7k480tffg1156-2", Family::Legacy), Ok((dir(&home), "abc".into())));
}

#[test]
fn without_a_prebuilt_package_ensure_asks_instead_of_compiling() {
    let home = ShortshiftHome { root: scratch("chipdb-consent") };
    let err = ensure_in(&home, "xc7k480tffg1156-2", Family::Legacy, false).unwrap_err();
    assert!(err.contains("no prebuilt chipdb for xc7k480tffg1156"), "{err}");
    assert!(err.contains("shortshift chipdb install xc7k480tffg1156-2"), "{err}");
    // an installed package needs neither
    fs::create_dir_all(dir(&home)).unwrap();
    fs::write(dir(&home).join("xc7k480tffg1156.bin"), "db").unwrap();
    fs::write(dir(&home).join("xc7k480tffg1156.sha256"), "abc").unwrap();
    assert_eq!(ensure_in(&home, "xc7k480tffg1156-2", Family::Legacy, false).unwrap().1, "abc");
    // the himbaechel family asks the same way, and never compiles on its own
    let err = ensure_in(&home, "xc7k480tffg1156-2", Family::Himbaechel, false).unwrap_err();
    assert!(err.contains("no prebuilt chipdb for xc7k480t (hb-"), "{err}");
    assert!(err.contains("`shortshift chipdb install xc7k480tffg1156-2`"), "{err}");
}

#[test]
fn himbaechel_chipdbs_are_per_die_and_shared_dies_use_the_bigger_one() {
    assert_eq!(die("xc7a35tcpg236-1"), "xc7a50t");
    assert_eq!(die("xc7a50tcsg324-1"), "xc7a50t");
    assert_eq!(die("xc7k480tffg1156-2"), "xc7k480t");
    assert_eq!(die("xc7z007sclg400-1"), "xc7z010");
    assert_eq!(die("xc7z020clg400-1"), "xc7z020");
    assert_eq!(die("xc7s50csga324-1"), "xc7s50");
    assert_eq!(die("xc7vx485tffg1761-2"), "xc7vx485t");
    assert_eq!(package_name("xc7a35tcpg236-1", Family::Legacy), "xc7a35tcpg236");
    assert_eq!(package_name("xc7a35tcpg236-1", Family::Himbaechel), "xc7a50t");
}

#[test]
fn the_two_families_coexist_and_each_names_its_install() {
    let home = ShortshiftHome { root: scratch("chipdb-families") };
    let hb = family_dir(&home, Family::Himbaechel);
    assert_eq!(hb, dir(&home).join(HIMBAECHEL_FAMILY));
    let err = require_in(&home, "xc7k480tffg1156-2", Family::Himbaechel).unwrap_err();
    assert!(err.contains("xc7k480t (hb-") && err.contains("chipdb install xc7k480tffg1156-2`"), "{err}");
    let err = require_in(&home, "xc7k480tffg1156-2", Family::Legacy).unwrap_err();
    assert!(err.contains("chipdb install xc7k480tffg1156-2 --legacy"), "{err}");
    fs::create_dir_all(&hb).unwrap();
    fs::write(dir(&home).join("xc7k480tffg1156.bin"), "legacy").unwrap();
    fs::write(dir(&home).join("xc7k480tffg1156.sha256"), "aaa").unwrap();
    // a legacy package is not a himbaechel one
    assert!(installed_in(&home, "xc7k480tffg1156-2", Family::Himbaechel).is_none());
    fs::write(hb.join("xc7k480t.bin"), "hb").unwrap();
    fs::write(hb.join("xc7k480t.sha256"), "bbb\n").unwrap();
    assert_eq!(require_in(&home, "xc7k480tffg1156-2", Family::Himbaechel), Ok((hb.clone(), "bbb".into())));
    assert_eq!(require_in(&home, "xc7k480tffg1156-2", Family::Legacy), Ok((dir(&home), "aaa".into())));
}

#[test]
fn openxc7_flows_name_their_family() {
    assert_eq!(openxc7_family(None), Ok(Family::Himbaechel));
    assert_eq!(openxc7_family(Some("openxc7")), Ok(Family::Himbaechel));
    assert_eq!(openxc7_family(Some("legacy")), Ok(Family::Legacy));
    assert!(openxc7_family(Some("mono")).unwrap_err().contains("openxc7 | legacy"));
    assert_ne!(openxc7_flow_name(Family::Legacy), openxc7_flow_name(Family::Himbaechel));
}

#[test]
fn addon_names_cover_every_pinned_chip_database() {
    let pins = crate::images::parse_pins(include_str!("../../../../modules/images.toml")).unwrap();
    let names: Vec<String> = packages_from(&pins).into_iter().map(|p| p.name).collect();
    // himbaechel packages (what builds use) first, by die; legacy ones after, by device
    assert!(names.contains(&"chipdb-xc7a50t".to_string()), "{names:?}");
    assert!(names.contains(&"chipdb-xc7k480t".to_string()), "{names:?}");
    assert!(names.contains(&"chipdb-legacy-xc7k480tffg1156".to_string()), "{names:?}");
    let first_legacy = names.iter().position(|n| n.starts_with("chipdb-legacy-")).unwrap();
    assert!(names[..first_legacy].iter().all(|n| !n.starts_with("chipdb-legacy-")));
    let hb480 = packages_from(&pins).into_iter().find(|p| p.name == "chipdb-xc7k480t").unwrap();
    assert!(hb480.prepackaged);
    assert_eq!(hb480.stem, "xc7k480t");
}

