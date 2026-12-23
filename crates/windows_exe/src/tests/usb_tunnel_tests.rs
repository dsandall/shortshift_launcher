use super::*;

#[test]
fn usbipd_is_reached_on_loopback_3240() {
    assert_eq!(usbipd_addr().to_string(), "127.0.0.1:3240");
}

#[test]
fn tail_keeps_the_last_lines_in_one_line() {
    let log = "[usbip-relay] adding usbip\n\nusbip: error: tcp connect\nusbip: error: import device\n";
    assert_eq!(tail(log, 2), "usbip: error: tcp connect; usbip: error: import device");
    assert_eq!(tail("", 3), "");
    assert_eq!(tail("one\n", 5), "one");
}

// A leftover grandchild holding the pipes (as `usbipd attach --wsl`'s wsl.exe does)
// must not keep status_within waiting, whether the command exits or times out.
#[cfg(unix)]
#[test]
fn status_within_does_not_wait_for_a_leftover_child() {
    let t = std::time::Instant::now();
    let mut c = Command::new("sh");
    c.args(["-c", "sleep 20 & echo started"]);
    assert!(status_within(c, 10).unwrap().success());
    assert!(t.elapsed() < Duration::from_secs(8), "took {:?}", t.elapsed());

    let t = std::time::Instant::now();
    let mut c = Command::new("sh");
    c.args(["-c", "sleep 20 & sleep 20"]);
    assert!(status_within(c, 1).unwrap_err().contains("within 1 seconds"));
    assert!(t.elapsed() < Duration::from_secs(5), "took {:?}", t.elapsed());
}
