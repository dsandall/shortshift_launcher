//! The code editors setup installs and the user settings it gives them, shared by
//! `shortshift setup` (Linux, macOS) and the Windows installer (windows_exe includes this
//! file by path). Pure: no file or process is touched here.

/// VS Code, or VSCodium: the same editor built from its MIT sources, without Microsoft's
/// telemetry and licence; its extensions come from Open VSX.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Editor {
    VsCode,
    Codium,
}

/// Vaporview, the editor's waveform viewer (opens a simulation's .vcd in a tab), on both
/// galleries; the slang extension's "open in waveform" goes to it.
pub const VAPORVIEW_EXTENSION: &str = "lramseyer.vaporview";

/// Surfer's extension: setup installed it up to 0.1.3 and removes it now (Vaporview is the
/// editor's viewer; Surfer stays an optional standalone app).
pub const SURFER_EXTENSION: &str = "surfer-project.surfer";

impl Editor {
    pub fn name(self) -> &'static str {
        match self {
            Editor::VsCode => "Visual Studio Code",
            Editor::Codium => "VSCodium",
        }
    }

    /// Opens folders of a WSL system through a server inside it: Microsoft's WSL
    /// extension, licensed for VS Code only. VSCodium has none that works: Open Remote -
    /// WSL (jeanp413, 0.0.5, April 2025) loses its server as soon as the wsl.exe that
    /// started it exits (its issue 32; tested with VSCodium 1.143 on 2026-12-08). VSCodium
    /// opens the Linux system's folders directly (\\wsl.localhost\...), its extensions
    /// running on Windows, and its terminal in the Linux system.
    pub fn wsl_extension(self) -> Option<&'static str> {
        match self {
            Editor::VsCode => Some("ms-vscode-remote.remote-wsl"),
            Editor::Codium => None,
        }
    }

    /// Extensions setup used to install, removed when present: slang replaces Verilog-HDL
    /// and Verible (and refuses to run beside Verilog-HDL); Vaporview replaces Surfer's.
    pub const RETIRED_EXTENSIONS: [&'static str; 3] = ["mshr-h.VerilogHDL", "CHIPSAlliance.verible", SURFER_EXTENSION];

    /// Slang supplies Verilog, SystemVerilog and XDC grammars on both galleries.
    pub fn language_extensions(self) -> &'static [&'static str] {
        &["Hudson-River-Trading.vscode-slang", "tamasfe.even-better-toml"]
    }

    /// The extensions setup installs from this editor's gallery.
    pub fn extensions(self) -> Vec<&'static str> {
        let mut v = vec![VAPORVIEW_EXTENSION];
        v.extend(self.language_extensions());
        v
    }

    /// The editor's user settings folder name (`~/.config/<this>/User` on Linux,
    /// `%APPDATA%\<this>\User` on Windows, `~/Library/Application Support/<this>/User` on
    /// macOS).
    pub fn config_dir_name(self) -> &'static str {
        match self {
            Editor::VsCode => "Code",
            Editor::Codium => "VSCodium",
        }
    }
}

/// The user settings setup writes for either editor, as (key, JSON value): extensions work
/// without a trust prompt (students open only their own folders), the first start is quiet
/// (no welcome page, tips, release notes, telemetry or AI chat), a WSL window gets the
/// language extensions by itself, and shortshift.toml is checked against its schema.
/// Where shortshift.toml's schema is published (its `$id`), with every release. Editors are
/// pointed here rather than at a local file: Even Better TOML did not pick up `file://`
/// associations on Linux VSCodium, and https works the same on every platform (taplo keeps
/// a disk cache, so it also works offline after the first fetch).
pub const SCHEMA_URL: &str = concat!("https://shortshift.doubularity.dev/schema/", env!("CARGO_PKG_VERSION"), ".json");
/// The latest schema: what the examples and docs in the repository name. `shortshift examples`
/// pins copied projects to [`SCHEMA_URL`], the installed version's own copy.
pub const SCHEMA_LATEST: &str = "https://shortshift.doubularity.dev/schema.json";

/// A copied example's bytes with its `#:schema` line pinned to this version's schema.
pub fn pin_schema(rel: &str, bytes: &[u8]) -> Vec<u8> {
    if rel.ends_with("shortshift.toml") {
        if let Ok(text) = std::str::from_utf8(bytes) {
            return text.replacen(SCHEMA_LATEST, SCHEMA_URL, 1).into_bytes();
        }
    }
    bytes.to_vec()
}

pub fn editor_settings(e: Editor, _local_schema_uri: &str) -> Vec<(&'static str, String)> {
    let schema_uri = SCHEMA_URL;
    let remote = e.extensions().iter().map(|i| format!("\"{i}\"")).collect::<Vec<_>>().join(", ");
    let mut v = vec![
        // students open only their own folders: no "do you trust the authors" prompt, which
        // also keeps every extension on in a folder of the Linux system
        ("security.workspace.trust.enabled", "false".to_string()),
        ("workbench.startupEditor", "\"none\"".to_string()),
        ("workbench.welcomePage.walkthroughs.openOnInstall", "false".to_string()),
        ("workbench.tips.enabled", "false".to_string()),
        ("update.showReleaseNotes", "false".to_string()),
        ("extensions.autoUpdate", "false".to_string()),
        ("extensions.autoCheckUpdates", "false".to_string()),
        ("update.mode", "\"manual\"".to_string()),
        ("git.openRepositoryInParentFolders", "\"never\"".to_string()),
        ("debug.showInStatusBar", "\"never\"".to_string()),
        ("window.commandCenter", "false".to_string()),
        ("workbench.layoutControl.enabled", "false".to_string()),
        ("editor.minimap.enabled", "false".to_string()),
        ("workbench.editor.empty.hint", "\"hidden\"".to_string()),
        ("slang.path", "\"shortshift\"".to_string()),
        ("slang.args", r#"["lsp", "slang"]"#.to_string()),
        ("workbench.editorAssociations", r#"{"*.vcd": "surfer.waveformViewer", "*.fst": "surfer.waveformViewer", "*.ghw": "surfer.waveformViewer"}"#.to_string()),
        ("telemetry.telemetryLevel", "\"off\"".to_string()),
        // setup installs the language and waveform extensions; the editor's own offer would come
        // first, while they are still arriving in a WSL window
        ("extensions.ignoreRecommendations", "true".to_string()),
        ("remote.defaultExtensionsIfInstalledLocally", format!("[{remote}]")),
        ("evenBetterToml.schema.associations", format!("{{ \"shortshift\\\\.toml$\": \"{schema_uri}\" }}")),
    ];
    if e == Editor::VsCode {
        v.push(("chat.disableAIFeatures", "true".to_string()));
    }
    v
}

/// Shell tasks setup writes to user-level tasks.json for every project.
pub const EDITOR_TASKS: &str = include_str!("../editor-tasks.json");

/// Token spans and a JSON copy of JSONC. Comments and trailing commas become spaces,
/// so spans still address the original text. serde_json validates the result.
fn task_json(existing: &str) -> Option<(serde_json::Value, Vec<(usize, usize)>)> {
    let bytes = existing.as_bytes();
    let mut clean = bytes.to_vec();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match bytes[i] {
            b if b.is_ascii_whitespace() => { i += 1; continue; }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' { clean[i] = b' '; i += 1; }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && &bytes[i..i + 2] != b"*/" { i += 1; }
                if i + 1 >= bytes.len() { return None; }
                i += 2;
                clean[start..i].fill(b' ');
                continue;
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' { i += 1; }
                    i += 1;
                }
                if i >= bytes.len() { return None; }
                i += 1;
            }
            _ => { i += 1; }
        }
        tokens.push((start, i));
    }
    for pair in tokens.windows(2) {
        if bytes[pair[0].0] == b',' && matches!(bytes[pair[1].0], b']' | b'}') {
            clean[pair[0].0] = b' ';
        }
    }
    Some((serde_json::from_slice(&clean).ok()?, tokens))
}

/// Add missing labels only, retaining existing tasks, comments and other fields.
/// None means no change; malformed JSONC or a non-array tasks field is left alone.
pub fn tasks_with(existing: &str) -> Option<String> {
    let existing = if existing.trim().is_empty() { "{}" } else { existing };
    let (value, tokens) = task_json(existing)?;
    let object = value.as_object()?;
    let defaults: serde_json::Value = serde_json::from_str(EDITOR_TASKS).ok()?;
    let tasks: &[serde_json::Value] = match object.get("tasks") {
        Some(v) => v.as_array()?,
        None => &[],
    };
    let additions: Vec<String> = defaults["tasks"].as_array()?.iter()
        .filter(|task| !tasks.iter().any(|old| old.get("label") == task.get("label")))
        .map(|task| serde_json::to_string_pretty(task).unwrap())
        .collect();
    if additions.is_empty() { return None; }

    let bytes = existing.as_bytes();
    let mut depth = 0;
    let mut tasks_end = None;
    let mut in_tasks = false;
    for (index, &(start, end)) in tokens.iter().enumerate() {
        if depth == 1 && bytes[start] == b'"'
            && tokens.get(index + 1).is_some_and(|&(s, _)| bytes[s] == b':')
            && serde_json::from_str::<String>(&existing[start..end]).ok().as_deref() == Some("tasks") {
            in_tasks = true;
        }
        match bytes[start] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth -= 1;
                if in_tasks && depth == 1 && bytes[start] == b']' {
                    tasks_end = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let (end_index, addition) = if object.contains_key("tasks") {
        (tasks_end?, additions.join(",\n"))
    } else {
        let version = if object.contains_key("version") { "" } else { "\"version\": \"2.0.0\",\n" };
        (tokens.len().checked_sub(1)?, format!("{version}\"tasks\": [\n{}\n]", additions.join(",\n")))
    };
    let end = tokens[end_index].0;
    let previous = tokens[end_index.checked_sub(1)?];
    let separator = if matches!(bytes[previous.0], b'[' | b'{' | b',') { "" } else { "," };
    // Put the separator before any end-of-line comment on the previous item.
    Some(format!("{}{separator}{}\n{addition}\n{}", &existing[..previous.1], &existing[previous.1..end], &existing[end..]))
}

/// VSCodium on Windows: its terminal opens in the WSL distribution `distro` (VSCodium
/// itself runs on Windows), in the folder that is open.
pub fn wsl_terminal_settings(distro: &str) -> Vec<(&'static str, String)> {
    vec![
        (
            "terminal.integrated.profiles.windows",
            format!("{{ \"shortshift\": {{ \"path\": \"C:\\\\Windows\\\\System32\\\\wsl.exe\", \"args\": [\"-d\", \"{distro}\"] }} }}"),
        ),
        ("terminal.integrated.defaultProfile.windows", "\"shortshift\"".to_string()),
    ]
}

/// An editor's user settings with each of `entries` added that the file does not set yet
/// (the student's own values win). The file is JSON with comments; an empty or missing one
/// becomes a fresh object. None: nothing to add, or not an object setup can safely extend.
pub fn settings_with(existing: &str, entries: &[(&str, String)]) -> Option<String> {
    let add: Vec<String> = entries
        .iter()
        .filter(|(k, _)| !existing.contains(&format!("\"{k}\"")))
        .map(|(k, v)| format!("    \"{k}\": {v}"))
        .collect();
    if add.is_empty() {
        return None;
    }
    let add = add.join(",\n");
    let t = existing.trim();
    if t.is_empty() {
        return Some(format!("{{\n{add}\n}}\n"));
    }
    if !t.starts_with('{') || !t.ends_with('}') {
        return None;
    }
    let body = t[1..t.len() - 1].trim_end();
    // a trailing comma is allowed in VS Code's settings; add one only when needed
    let sep = if body.trim().is_empty() || body.ends_with(',') { "" } else { "," };
    Some(format!("{{{body}{sep}\n{add}\n}}\n"))
}

/// VSCodium's activity bar with Run and Debug unpinned (what right-click → Hide stores),
/// from the stored `workbench.activity.pinnedViewlets2` list (absent on a fresh install).
pub fn pinned_without_debug(existing: Option<&str>) -> String {
    let mut items: Vec<serde_json::Value> = existing.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    let mut found = false;
    for it in &mut items {
        if it["id"] == "workbench.view.debug" {
            it["pinned"] = serde_json::Value::Bool(false);
            found = true;
        }
    }
    if !found {
        items.push(serde_json::json!({"id": "workbench.view.debug", "pinned": false, "visible": false, "order": 3}));
    }
    serde_json::to_string(&items).unwrap_or_default()
}

/// Hide Run and Debug and Accounts in VSCodium's activity bar: neither has a setting, so
/// this writes the window state the editor keeps in `User/globalStorage/state.vscdb`, as its
/// own right-click → Hide does. Only while VSCodium is closed (it rewrites the state when it
/// quits): the caller checks. Creates the database on a fresh install.
pub fn hide_activity_items(user_dir: &std::path::Path) -> Result<(), String> {
    let dir = user_dir.join("globalStorage");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let db = rusqlite::Connection::open(dir.join("state.vscdb")).map_err(|e| e.to_string())?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)")
        .map_err(|e| e.to_string())?;
    let key = "workbench.activity.pinnedViewlets2";
    let old: Option<String> = db
        .query_row("SELECT value FROM ItemTable WHERE key = ?1", [key], |r| r.get::<_, String>(0))
        .ok();
    db.execute("INSERT OR REPLACE INTO ItemTable (key, value) VALUES (?1, ?2)", [key, &pinned_without_debug(old.as_deref())])
        .map_err(|e| e.to_string())?;
    db.execute("INSERT OR REPLACE INTO ItemTable (key, value) VALUES ('workbench.activity.showAccounts', 'false')", [])
        .map_err(|e| e.to_string())?;
    Ok(())
}

