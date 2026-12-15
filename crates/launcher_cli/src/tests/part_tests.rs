use super::*;

#[test]
fn family_from_the_part_prefix() {
    assert_eq!(family("xc7a50tcpg236-1"), Some("artix7"));
    assert_eq!(family("xc7a100tcsg324-1"), Some("artix7"));
    assert_eq!(family("XC7K480TFFG1156-2"), Some("kintex7"));
    assert_eq!(family("xc7z020clg400-1"), Some("zynq7"));
    assert_eq!(family("xc7s50csga324-1"), Some("spartan7"));
    assert_eq!(family("xcku040-ffva1156-2-e"), None);
}

#[test]
fn opensstore_refuses_only_kintex7_and_non_7_series() {
    assert_eq!(opensstore_refusal("xc7a50tcpg236-1"), None);
    assert_eq!(opensstore_refusal("xc7a100tcsg324-1"), None);
    assert_eq!(opensstore_refusal("xc7z020clg400-1"), None);
    let k7 = opensstore_refusal("xc7k480tffg1156-2").unwrap();
    assert!(
        k7.contains("himbaechel") && k7.contains("xc7k480tffg1156-2"),
        "{k7}"
    );
    assert!(opensstore_refusal("xcvu9p-flga2104-2").is_some());
}
