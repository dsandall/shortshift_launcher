use super::*;
use serde_json::json;

#[test]
fn windows_views_of_the_distro_become_linux_paths() {
    let d = "shortshift";
    assert_eq!(to_linux("file://wsl.localhost/shortshift/home/s/rca/rca.v", d).as_deref(), Some("file:///home/s/rca/rca.v"));
    assert_eq!(to_linux("file://wsl%24/shortshift/home/s/a.sv", d).as_deref(), Some("file:///home/s/a.sv"));
    assert_eq!(to_linux("file://WSL.LOCALHOST/Shortshift/home/s", d).as_deref(), Some("file:///home/s"));
    assert_eq!(to_linux("\\\\wsl.localhost\\shortshift\\home\\s\\rca", d).as_deref(), Some("/home/s/rca"));
    assert_eq!(to_linux("\\\\wsl$\\shortshift\\home\\s", d).as_deref(), Some("/home/s"));
    // another distribution, a longer name, a Windows drive, or plain text: untouched
    assert_eq!(to_linux("file://wsl.localhost/Ubuntu/home/s", d), None);
    assert_eq!(to_linux("file://wsl.localhost/shortshift2/home/s", d), None);
    assert_eq!(to_linux("file:///c%3A/Users/s/a.v", d), None);
    assert_eq!(to_linux("module rca", d), None);
}

#[test]
fn linux_uris_go_back_through_the_share_the_editor_used() {
    assert_eq!(to_windows("file:///home/s/a.v", "shortshift", "wsl.localhost").as_deref(), Some("file://wsl.localhost/shortshift/home/s/a.v"));
    assert_eq!(to_windows("file:///home/s/a.v", "shortshift", "wsl$").as_deref(), Some("file://wsl$/shortshift/home/s/a.v"));
    assert_eq!(to_windows("/home/s/a.v", "shortshift", "wsl.localhost"), None);
}

#[test]
fn every_uri_in_a_message_is_rewritten_both_ways() {
    let d = "shortshift";
    let msg = json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {
        "uri": "file://wsl.localhost/shortshift/home/s/rca/rca.v", "languageId": "verilog", "version": 1,
        "text": "module rca; // file:///not/a/uri\nendmodule"}}});
    let body = serde_json::to_vec(&msg).unwrap();
    let inbound = map_body(&body, &|s| to_linux(s, d));
    let v: serde_json::Value = serde_json::from_slice(&inbound).unwrap();
    assert_eq!(v["params"]["textDocument"]["uri"], "file:///home/s/rca/rca.v");
    assert_eq!(v["params"]["textDocument"]["text"], msg["params"]["textDocument"]["text"], "source text is never rewritten");
    let diag = json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
        "uri": "file:///home/s/rca/rca.v", "diagnostics": [{"message": "x", "relatedInformation": [
            {"location": {"uri": "file:///home/s/rca/tb.v"}}]}]}});
    let out = map_body(&serde_json::to_vec(&diag).unwrap(), &|s| to_windows(s, d, "wsl.localhost"));
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["params"]["uri"], "file://wsl.localhost/shortshift/home/s/rca/rca.v");
    assert_eq!(v["params"]["diagnostics"][0]["relatedInformation"][0]["location"]["uri"], "file://wsl.localhost/shortshift/home/s/rca/tb.v");
}

#[test]
fn frames_round_trip_with_their_new_length() {
    let mut buf = Vec::new();
    write_frame(&mut buf, "{\"a\":\"é\"}".as_bytes()).unwrap();
    assert!(buf.starts_with(b"Content-Length: 10\r\n\r\n"), "length counts UTF-8 bytes");
    let mut r = std::io::BufReader::new(&buf[..]);
    assert_eq!(read_frame(&mut r).unwrap().unwrap(), "{\"a\":\"é\"}".as_bytes());
    assert!(read_frame(&mut r).unwrap().is_none());
    let mut r = std::io::BufReader::new(&b"Content-Type: x\r\ncontent-length: 2\r\n\r\n{}"[..]);
    assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"{}");
}

#[test]
fn the_server_starts_in_the_workspace_folder() {
    let d = "shortshift";
    let init = json!({"method": "initialize", "params": {"rootUri": "file://wsl.localhost/shortshift/home/s/my%20proj",
        "workspaceFolders": [{"uri": "file://wsl.localhost/shortshift/home/s/rca", "name": "rca"}]}});
    assert_eq!(workspace_dir(&init, d).as_deref(), Some("/home/s/rca"));
    let init = json!({"method": "initialize", "params": {"rootUri": "file://wsl.localhost/shortshift/home/s/my%20proj"}});
    assert_eq!(workspace_dir(&init, d).as_deref(), Some("/home/s/my proj"));
    let init = json!({"method": "initialize", "params": {"rootPath": "\\\\wsl$\\shortshift\\home\\s\\x"}});
    assert_eq!(workspace_dir(&init, d).as_deref(), Some("/home/s/x"));
    let init = json!({"method": "initialize", "params": {"rootUri": "file:///c%3A/Users/s/proj"}});
    assert_eq!(workspace_dir(&init, d), None, "a project on C: cannot be served from the Linux system");
    assert_eq!(host_in(&init.to_string(), d), None);
    assert_eq!(host_in(r#"{"rootUri":"file://wsl%24/shortshift/home"}"#, d), Some("wsl$"));
}
