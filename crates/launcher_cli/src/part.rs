//! What a part name says about the flows that can build it: its 7-series family.

/// The 7-series family of `part`, as prjxray-db names its directories.
pub fn family(part: &str) -> Option<&'static str> {
    let dev = crate::chipdb::device(part);
    [
        ("xc7a", "artix7"),
        ("xc7k", "kintex7"),
        ("xc7z", "zynq7"),
        ("xc7s", "spartan7"),
    ]
    .into_iter()
    .find(|(prefix, _)| dev.starts_with(prefix))
    .map(|(_, f)| f)
}

/// Why opensstore cannot build `part`, or `None` when it can: any 7-series family the
/// legacy nextpnr-xilinx fork reaches, except Kintex-7, which waits for the himbaechel
/// rebase.
pub fn opensstore_refusal(part: &str) -> Option<String> {
    match family(part) {
        Some("kintex7") => Some(format!(
            "opensstore does not build Kintex-7 parts yet ({part}): the split flow moves to \
             openXC7/nextpnr (himbaechel) first, then comes to the Kintex-7. \
             Use --toolchain openxc7 or vivado"
        )),
        Some(_) => None,
        None => Some(format!(
            "opensstore builds 7-series parts (xc7a/xc7z/xc7s); {part} is not one"
        )),
    }
}

#[cfg(test)]
#[path = "tests/part_tests.rs"]
mod tests;
