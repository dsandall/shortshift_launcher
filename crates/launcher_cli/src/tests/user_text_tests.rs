//! The user-text rule: no filler or sales words in what beginners read. Scans the
//! beginner-facing docs whole, and the lines of the beginner-facing sources that print or
//! show text (messages, prompts, errors, help comments, the Windows window's labels).

const BANNED: [&str; 12] = [
    "simply", "just", "easily", "seamless", "seamlessly", "powerful", "robust", "leverage",
    "effortless", "blazing", "let's", "worth noting",
];

/// The phrase "note that" is checked separately (two words).
fn hits(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut found = Vec::new();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .collect();
    for b in BANNED.iter().filter(|b| !b.contains(' ')) {
        if words.contains(b) {
            found.push(b.to_string());
        }
    }
    for p in ["worth noting", "note that"] {
        if lower.contains(p) {
            found.push(p.to_string());
        }
    }
    found
}

/// Lines of a source file that carry user-facing text.
fn text_lines(src: &str, help_comments: bool) -> Vec<(usize, String)> {
    const MARKERS: [&str; 10] =
        ["println!", "eprintln!", "writeln!", "format!", "Err(", "ask(", "question:", "ui.label", "say!", "row(ui"];
    src.lines()
        .enumerate()
        .filter(|(_, l)| {
            let t = l.trim_start();
            (help_comments && t.starts_with("///")) || (!t.starts_with("//") && MARKERS.iter().any(|m| l.contains(m)))
        })
        .map(|(i, l)| (i + 1, l.to_string()))
        .collect()
}

#[test]
fn beginner_text_has_no_filler_words() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut bad = Vec::new();
    let docs = ["README.md", "guides/reference.md", "guides/setup.md", "guides/example-rca.md", "guides/new-project.md", "packaging/install.sh", "examples/riscv-hazard3/README.md"];
    for d in docs {
        let text = std::fs::read_to_string(root.join(d)).unwrap_or_default();
        for (i, l) in text.lines().enumerate() {
            for h in hits(l) {
                bad.push(format!("{d}:{}: {h}", i + 1));
            }
        }
    }
    let sources = [
        ("crates/launcher_cli/src/main.rs", true),
        ("crates/launcher_cli/src/setup.rs", false),
        ("crates/launcher_cli/src/doctor.rs", false),
        ("crates/launcher_cli/src/images.rs", false),
        ("crates/launcher_cli/src/chipdb.rs", false),
        ("crates/launcher_cli/src/update.rs", false),
        ("crates/launcher_cli/src/uninstall.rs", false),
        ("crates/launcher_cli/src/sim.rs", false),
        ("crates/launcher_cli/src/tool_output.rs", false),
        ("crates/launcher_cli/src/flash.rs", false),
        ("crates/launcher_cli/src/run.rs", false),
        ("crates/windows_exe/src/gui.rs", false),
        ("crates/windows_exe/src/main.rs", false),
    ];
    for (f, help) in sources {
        let Ok(src) = std::fs::read_to_string(root.join(f)) else { continue };
        for (n, l) in text_lines(&src, help) {
            for h in hits(&l) {
                bad.push(format!("{f}:{n}: {h}"));
            }
        }
    }
    assert!(bad.is_empty(), "filler words in beginner-facing text:\n{}", bad.join("\n"));
}

#[test]
fn the_check_finds_what_it_should() {
    assert_eq!(hits("Just run it"), ["just"]);
    assert_eq!(hits("Note that the board"), ["note that"]);
    assert!(hits("adjust the justified text").is_empty());
}
