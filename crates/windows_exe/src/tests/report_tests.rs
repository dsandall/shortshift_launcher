use super::split_lines;

// All test log writers share an isolated path, including spawned threads. No global
// environment mutation (tests run concurrently), and never the repository/user log.
pub(super) fn test_log_path() -> std::path::PathBuf {
    static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("shortshift-report-test-{}-{unique}", std::process::id())).join("setup.log")
    }).clone()
}

#[test]
fn unit_test_logs_never_use_the_repo_or_user_log() {
    let p = crate::report::log_path();
    assert!(p.starts_with(std::env::temp_dir()));
    assert_eq!(p, test_log_path());
    crate::report::log_only("test log isolation");
    assert!(std::fs::read_to_string(p).unwrap().contains("test log isolation"));
}

/// Encode text as UTF-16LE bytes, optionally with a BOM, the way wsl.exe emits it.
fn utf16(text: &str, bom: bool) -> Vec<u8> {
    let mut b = Vec::new();
    if bom {
        b.extend([0xff, 0xfe]);
    }
    for u in text.encode_utf16() {
        b.extend(u.to_le_bytes());
    }
    b
}

#[test]
fn plain_lf_lines() {
    let mut pending = b"a\nb\nc\n".to_vec();
    assert_eq!(split_lines(&mut pending), ["a", "b", "c"]);
    assert!(pending.is_empty());
}

#[test]
fn cr_progress_lines() {
    let mut pending = b"1%\r2%\r".to_vec();
    assert_eq!(split_lines(&mut pending), ["1%", "2%"]);
    assert!(pending.is_empty());
}

#[test]
fn crlf_lines() {
    let mut pending = b"a\r\nb\r\n".to_vec();
    assert_eq!(split_lines(&mut pending), ["a", "b"]);
    assert!(pending.is_empty());
}

#[test]
fn utf16le_with_bom() {
    let text = "line1\r\nline2\r\n";
    let mut pending = utf16(text, true);
    assert_eq!(split_lines(&mut pending), ["line1", "line2"]);
    assert!(pending.is_empty());
}

#[test]
fn utf16le_without_bom() {
    let text = "line1\r\nline2\r\n";
    let mut pending = utf16(text, false);
    assert_eq!(split_lines(&mut pending), ["line1", "line2"]);
    assert!(pending.is_empty());
}

#[test]
fn utf16le_cr_progress() {
    // Progress bars use \r in UTF-16 too.
    let text = "0%\r50%\r100%\r";
    let mut pending = utf16(text, false);
    assert_eq!(split_lines(&mut pending), ["0%", "50%", "100%"]);
    assert!(pending.is_empty());
}

#[test]
fn bom_never_appears_in_lines() {
    let text = "first\r\nsecond\r\n";
    let mut pending = utf16(text, true);
    let lines = split_lines(&mut pending);
    assert_eq!(lines, ["first", "second"]);
    assert!(lines.iter().all(|l| !l.contains('\u{feff}')));
}

#[test]
fn trailing_partial_line_stays_in_pending() {
    let mut pending = b"a\nb".to_vec();
    assert_eq!(split_lines(&mut pending), ["a"]);
    assert_eq!(pending, b"b");
}

#[test]
fn utf16le_trailing_partial_line_stays_in_pending() {
    let mut pending = utf16("a\r\nb", false);
    assert_eq!(split_lines(&mut pending), ["a"]);
    assert_eq!(pending, utf16("b", false));
}

#[test]
fn blank_lines_dropped() {
    let mut pending = b"a\n\n  \nb\n".to_vec();
    assert_eq!(split_lines(&mut pending), ["a", "b"]);
    assert!(pending.is_empty());
}

#[test]
fn spawn_detached_reports_a_program_that_cannot_start() {
    // must not panic or block; the failure goes to the log
    crate::report::spawn_detached(std::process::Command::new("shortshift-no-such-program"));
}
