use super::*;
use crate::testutil::scratch;

fn package(home: &ShortshiftHome, part: &str, built_for: &str) -> PathBuf {
    let d = part_dir(home, part);
    fs::create_dir_all(d.join("rapidwright")).unwrap();
    fs::write(d.join("conn.db"), "conn").unwrap();
    fs::write(d.join("rapidwright/xc7a100t_db.dat"), "rw").unwrap();
    let ident = Identity {
        schema: 1,
        part: built_for.into(),
        family: "artix7".into(),
        die: "xc7a100t".into(),
        conn_db: "conn.db".into(),
        conn_db_sha256: svelab::sha256_bytes(b"conn"),
        rapidwright_device: "rapidwright/xc7a100t_db.dat".into(),
        rapidwright_device_sha256: svelab::sha256_bytes(b"rw"),
        sta_image_id: Some("sha256:sta".into()),
    };
    fs::write(d.join("identity.json"), serde_json::to_string(&ident).unwrap()).unwrap();
    d
}

#[test]
fn the_study_device_needs_no_package() {
    assert!(in_image("xc7a50tcpg236-1") && in_image("xc7a35tcpg236-1"));
    assert!(!in_image("xc7a100tcsg324-1") && !in_image("xc7k480tffg1156-2"));
}

#[test]
fn a_package_is_found_only_for_its_exact_part_and_verifies() {
    let home = ShortshiftHome { root: scratch("oracle-data-home") };
    assert!(installed(&home, "xc7a100tcsg324-1").is_none());
    let d = package(&home, "xc7a100tcsg324-1", "xc7a100tcsg324-1");
    let (found, ident) = installed(&home, "XC7A100TCSG324-1").unwrap();
    assert_eq!(found, d);
    verify(&d, &ident).unwrap();
    // another speed grade is another package (Vivado times at the part fasm2bels writes)
    assert!(installed(&home, "xc7a100tcsg324-2").is_none());
    // a package whose identity names another part is not this part's
    package(&home, "xc7a100tcsg324-3", "xc7a100tcsg324-1");
    assert!(installed(&home, "xc7a100tcsg324-3").is_none());
    // a changed file fails verification
    fs::write(d.join("conn.db"), "other").unwrap();
    assert!(verify(&d, &ident).unwrap_err().contains("conn.db sha256"));
}
