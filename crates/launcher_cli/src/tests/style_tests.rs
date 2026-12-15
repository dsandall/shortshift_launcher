use super::decide;

#[test]
fn color_only_on_a_real_terminal() {
    assert!(decide(true, false, Some("xterm-256color"), None));
    assert!(decide(true, false, None, None));
    assert!(!decide(false, false, Some("xterm-256color"), None), "piped output stays plain");
    assert!(!decide(true, false, Some("dumb"), None));
}

#[test]
fn no_color_wins_and_force_overrides_a_pipe() {
    assert!(!decide(true, true, Some("xterm"), Some("1")));
    assert!(decide(false, false, None, Some("1")));
    assert!(!decide(false, false, None, Some("0")));
}
