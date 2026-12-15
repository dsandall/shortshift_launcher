//! `shortshift view`: pictures of a design, drawn by the toolchain image's Yosys (the same
//! Yosys `build` uses) and Graphviz, written as SVG under `build/views/`.
//!
//! - `schematic`: the flattened design as gates (`proc; flatten; opt`), before mapping;
//! - `synth`: the same after `synth_xilinx`, as the FPGA's cells (LUTs, carry chains, FFs);
//! - `blocks`: the top module with its submodules as boxes (no flattening);
//! - `fsm`: each state machine Yosys can extract, as a state graph;
//! - `deps`: which module instantiates which.

use crate::design_decl::DesignDecl;
use crate::ShortshiftHome;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const VIEWS: [&str; 5] = ["schematic", "synth", "blocks", "fsm", "deps"];

/// `read_verilog -sv` for each HDL source, as a Yosys script prefix.
pub fn read_script(sources: &[String]) -> Result<String, String> {
    let mut s = String::new();
    for src in sources {
        let lower = src.to_ascii_lowercase();
        if lower.ends_with(".v") || lower.ends_with(".sv") || lower.ends_with(".vh") || lower.ends_with(".svh") {
            if lower.ends_with(".vh") || lower.ends_with(".svh") {
                continue; // headers come in through `include
            }
            s.push_str(&format!("read_verilog -sv \"{src}\"; "));
        } else {
            return Err(format!("{src}: views read Verilog and SystemVerilog only"));
        }
    }
    Ok(s)
}

/// The Yosys script for a view that Yosys draws itself (`show`), writing `<prefix>.svg`.
pub fn show_script(view: &str, read: &str, top: &str, prefix: &str) -> Option<String> {
    let show = format!("show -format dot -prefix {prefix} -notitle -stretch {top}");
    Some(match view {
        "schematic" => format!("{read}hierarchy -top {top}; proc; flatten; delete t:$scopeinfo; opt -purge; clean -purge; {show}"),
        "synth" => format!("{read}synth_xilinx -flatten -top {top}; delete t:$scopeinfo; clean -purge; {show}"),
        "blocks" => format!("{read}hierarchy -top {top}; proc; opt_clean; show -format dot -prefix {prefix} -notitle {top}"),
        _ => return None,
    })
}

/// A bit range for people: `3:0` → `[3:0]`, `4:4` → `[4]`.
fn bits(r: &str) -> String {
    match r.split_once(':') {
        Some((h, l)) if h == l => format!("[{h}]"),
        _ => format!("[{r}]"),
    }
}

/// The value of `key="..."` in a dot attribute list.
fn attr<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let i = line.find(&format!("{key}=\""))? + key.len() + 2;
    let rest = &line[i..];
    let mut end = 0;
    let b = rest.as_bytes();
    while end < b.len() && !(b[end] == b'"' && (end == 0 || b[end - 1] != b'\\')) {
        end += 1;
    }
    Some(&rest[..end])
}

/// Yosys `show` labels bit slices `7:4 - 3:0` (source bits - destination bits). Relabel each
/// slice with the signals it joins, `sw[7:4] → adder.b[3:0]`, from the edges around it.
pub fn readable_dot(dot: &str) -> String {
    // node id → name: ports and constants by label, cell ports as `instance.port`
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut edges: Vec<(String, String)> = Vec::new();
    for line in dot.lines() {
        let t = line.trim();
        if let Some((l, r)) = t.split_once(" -> ") {
            let r = r.split_whitespace().next().unwrap_or("");
            let strip = |e: &str| e.trim_end_matches(":e").trim_end_matches(":w").to_string();
            edges.push((strip(l), strip(r)));
            continue;
        }
        let Some(id) = t.split_whitespace().next() else { continue };
        let Some(label) = attr(t, "label") else { continue };
        if t.contains("shape=record") && !t.contains("style=rounded") {
            // {{<p3> a|<p4> b}|adder\nrca4|{<p6> cout}}
            let inst = label.split('|').find(|f| !f.contains('<')).map(|f| f.trim_matches(['{', '}']).split("\\n").next().unwrap_or("").to_string()).unwrap_or_default();
            for f in label.split('|') {
                let f = f.trim_matches(['{', '}', ' ']);
                if let Some((port, pname)) = f.strip_prefix('<').and_then(|f| f.split_once('>')) {
                    names.insert(format!("{id}:{port}"), format!("{inst}.{}", pname.trim()));
                }
            }
        } else if !t.contains("style=rounded") {
            names.insert(id.to_string(), label.replace("\\n", " "));
        }
    }
    let name_of = |end: &str| names.get(end).cloned();
    let mut out = String::new();
    for line in dot.lines() {
        let t = line.trim();
        let (Some(id), Some(label)) = (t.split_whitespace().next(), attr(t, "label")) else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        if !(t.contains("shape=record") && t.contains("style=rounded") && label.contains(" - ")) {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let pieces: Vec<String> = label
            .split('|')
            .map(|piece| {
                let piece = piece.trim();
                let (port, ranges) = piece.strip_prefix('<').and_then(|p| p.split_once('>')).map(|(a, b)| (a.to_string(), b.trim())).unwrap_or_default();
                let Some((src_r, dst_r)) = ranges.split_once(" - ") else { return piece.to_string() };
                let me = format!("{id}:{port}");
                let src = edges.iter().find(|(_, r)| *r == me).or_else(|| edges.iter().find(|(_, r)| r == id)).and_then(|(l, _)| name_of(l));
                let dst = edges.iter().find(|(l, _)| *l == me).or_else(|| edges.iter().find(|(l, _)| l == id)).and_then(|(_, r)| name_of(r));
                let side = |n: Option<String>, r: &str| format!("{}{}", n.unwrap_or_default(), bits(r.trim()));
                format!("<{port}> {} → {}", side(src, src_r), side(dst, dst_r))
            })
            .collect();
        out.push_str(&line.replacen(&format!("label=\"{label}\""), &format!("label=\"{}\"", pieces.join("|")), 1));
        out.push('\n');
    }
    out
}

/// `deps`: module → the modules it instantiates, from Yosys's JSON after `hierarchy`.
pub fn deps_dot(json: &str, top: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("Yosys JSON: {e}"))?;
    let modules = v["modules"].as_object().ok_or("Yosys JSON has no modules")?;
    let names: BTreeSet<&str> = modules.keys().map(String::as_str).collect();
    let mut dot = String::from("digraph deps {\n  rankdir=TB; node [shape=box, style=rounded, fontname=\"sans-serif\"];\n");
    dot.push_str(&format!("  \"{top}\" [style=\"rounded,bold\"];\n"));
    // Yosys names a parameterized copy `$paramod$<hash>\name`: show it as `name`
    for n in &names {
        if let Some(short) = n.strip_prefix("$paramod").and_then(|r| r.rsplit('\\').next()) {
            dot.push_str(&format!("  \"{n}\" [label=\"{short}\"];\n"));
        }
    }
    for (m, body) in modules {
        let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
        if let Some(cells) = body["cells"].as_object() {
            for c in cells.values() {
                if let Some(t) = c["type"].as_str().filter(|t| names.contains(t)) {
                    *uses.entry(t).or_default() += 1;
                }
            }
        }
        for (t, n) in uses {
            let label = if n > 1 { format!(" [label=\"×{n}\"]") } else { String::new() };
            dot.push_str(&format!("  \"{m}\" -> \"{t}\"{label};\n"));
        }
    }
    dot.push_str("}\n");
    Ok(dot)
}

/// `fsm`: a KISS2 file (Yosys `fsm_export`) as a Graphviz state graph. Transitions between
/// the same two states are merged; each edge shows its input pattern / outputs.
/// Names for an extracted FSM: its states by the enum the state register was declared
/// with, and its inputs by signal (Yosys's own `$eq$file:line$n` nets as `== (file.sv:n)` when the source text cannot be shown).
#[derive(Default, Debug)]
pub struct FsmNames {
    pub states: BTreeMap<String, String>,
    pub inputs: Vec<String>,
}

/// An enum declared without a type name (`enum { IDLE, SEND } state;`): Yosys keeps no
/// names for it, so read them from the source. `files` are (name, text); the declaration
/// of `wire`'s last segment is taken from the file named after the instance when more than
/// one file declares it. Values count up from 0 unless given (`= 2`, `= 2'b10`).
pub fn source_enum(files: &[(String, String)], wire: &str) -> BTreeMap<String, String> {
    let mut segs = wire.rsplit('.');
    let base = segs.next().unwrap_or(wire);
    let inst = segs.next().unwrap_or("");
    let mut found: Vec<(&String, BTreeMap<String, String>)> = Vec::new();
    for (name, text) in files {
        let t = crate::sources::strip_comments(text);
        let mut from = 0;
        while let Some(k) = t[from..].find("enum").map(|k| k + from) {
            from = k + 4;
            let (Some(open), Some(close)) = (t[k..].find('{').map(|o| o + k), t[k..].find('}').map(|c| c + k)) else { break };
            if close < open || t[k + 4..open].contains(';') {
                continue;
            }
            let after = t[close + 1..].split(';').next().unwrap_or("");
            if !after.split([',', ' ', '\n', '\t']).any(|w| w.trim() == base) {
                continue;
            }
            let mut map = BTreeMap::new();
            let mut next: u128 = 0;
            for item in t[open + 1..close].split(',') {
                let (n, v) = item.split_once('=').map(|(n, v)| (n.trim(), Some(v.trim()))).unwrap_or((item.trim(), None));
                if n.is_empty() {
                    continue;
                }
                if let Some(v) = v {
                    let v = v.replace('_', "");
                    let parsed = match v.split_once('\'') {
                        Some((_, lit)) => {
                            let (radix, digits) = lit.split_at(1);
                            u128::from_str_radix(digits, match radix.to_ascii_lowercase().as_str() { "b" => 2, "h" => 16, "o" => 8, _ => 10 }).ok()
                        }
                        None => v.parse().ok(),
                    };
                    if let Some(x) = parsed { next = x; }
                }
                map.insert(format!("{next:b}"), n.to_string());
                next += 1;
            }
            found.push((name, map));
        }
    }
    let pick = found.iter().position(|(n, _)| !inst.is_empty() && n.contains(inst)).unwrap_or(0);
    if found.len() == 1 || found.iter().any(|(n, _)| !inst.is_empty() && n.contains(inst)) {
        found.swap_remove(pick).1
    } else {
        BTreeMap::new()
    }
}

/// `fsm_info`'s report split per FSM: (state wire, that FSM's text).
pub fn fsm_sections(info: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in info.lines() {
        let t = l.trim();
        if let Some(w) = t.strip_prefix("Information on FSM").and_then(|r| r.rsplit_once('(')).map(|(_, w)| w.trim_end_matches("):").trim_end_matches(')').trim_start_matches('\\').to_string()) {
            out.push((w, String::new()));
        }
        if let Some((_, text)) = out.last_mut() {
            text.push_str(l);
            text.push('\n');
        }
    }
    out
}

impl FsmNames {
    /// A state's name by its encoding, compared as a number (an untyped enum is 32 bits;
    /// Yosys trims the bits no state uses). The encoding itself when no name matches.
    pub fn state(&self, code: &str) -> String {
        let num = |b: &str| u128::from_str_radix(b, 2).ok();
        num(code)
            .and_then(|n| self.states.iter().find(|(k, _)| num(k) == Some(n)).map(|(_, v)| v.clone()))
            .unwrap_or_else(|| code.to_string())
    }

    /// Input `i` is a reset (named reset/rst).
    pub fn is_reset(&self, i: usize) -> bool {
        self.inputs.get(i).is_some_and(|n| {
            let l = n.to_ascii_lowercase();
            l.contains("reset") || l == "rst" || l.ends_with("_rst") || l.starts_with("rst_")
        })
    }

    pub fn read_in(info: &str, json: &str, top: &str, src: &dyn Fn(&str) -> Option<String>) -> FsmNames {
        let mut n = FsmNames::default();
        let mut wire = None;
        let mut in_inputs = false;
        for l in info.lines() {
            let t = l.trim();
            if t.starts_with("Information on FSM") && wire.is_none() {
                wire = t.rsplit_once('(').map(|(_, w)| w.trim_end_matches("):").trim_end_matches(')').trim_start_matches('\\').to_string());
            }
            if t == "Input signals:" {
                in_inputs = true;
                continue;
            }
            if in_inputs {
                match t.split_once(": ") {
                    Some((i, sig)) if i.chars().all(|c| c.is_ascii_digit()) => n.inputs.push(signal_name_in(sig, src)),
                    _ => in_inputs = false,
                }
            }
        }
        if let (Some(w), Ok(v)) = (wire, serde_json::from_str::<serde_json::Value>(json)) {
            if let Some(attrs) = v["modules"][top]["netnames"][&w]["attributes"].as_object() {
                for (k, val) in attrs {
                    if let (Some(bits), Some(name)) = (k.strip_prefix("enum_value_"), val.as_str()) {
                        n.states.insert(bits.to_string(), name.trim_start_matches('\\').to_string());
                    }
                }
            }
        }
        n
    }
}

/// `\\CU_RESET` → `CU_RESET`; `$ne$ControlUnit.sv:108$34_Y` → its source text, else `!= (ControlUnit.sv:108)`.
/// The expression around `sym` on line `line` of `file`, as written: `CU_OPCODE != LOAD`
/// from `if (CU_OPCODE != LOAD) begin`. None when the line cannot be read or the
/// expression is long.
pub fn source_expr(text: &str, line: usize, sym: &str) -> Option<String> {
    let l = text.lines().nth(line.checked_sub(1)?)?;
    let l = l.split("//").next().unwrap_or(l);
    let at = l.find(sym)?;
    let b = l.as_bytes();
    // left: back to an unmatched '(' or the start of a statement
    let mut i = at;
    let mut depth = 0i32;
    while i > 0 {
        let c = b[i - 1];
        if c == b')' { depth += 1; }
        if c == b'(' { if depth == 0 { break; } depth -= 1; }
        if depth == 0 && (c == b'=' && i >= 2 && !b"!<>=".contains(&b[i - 2]) && b.get(i) != Some(&b'=') || c == b';' || c == b'?' || c == b':') { break; }
        i -= 1;
    }
    // right: forward to an unmatched ')' or the end of the statement
    let mut j = at + sym.len();
    depth = 0;
    while j < b.len() {
        let c = b[j];
        if c == b'(' { depth += 1; }
        if c == b')' { if depth == 0 { break; } depth -= 1; }
        if depth == 0 && (c == b';' || c == b'?' || c == b',') { break; }
        j += 1;
    }
    let e = l[i..j].trim().trim_start_matches("if").trim();
    let e = e.trim_start_matches('(').trim_end_matches(')').trim();
    (!e.is_empty() && e.len() <= 40).then(|| e.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A Yosys signal's display name, showing a Yosys net as the source expression it came from when
/// `read(file)` gives that file's text.
pub fn signal_name_in(sig: &str, read: &dyn Fn(&str) -> Option<String>) -> String {
    const OPS: [(&str, &str); 17] = [
        ("eq", "=="), ("ne", "!="), ("lt", "<"), ("le", "<="), ("gt", ">"), ("ge", ">="),
        ("logic_or", "||"), ("logic_and", "&&"), ("logic_not", "!"), ("and", "&"), ("or", "|"),
        ("not", "~"), ("xor", "^"), ("reduce_or", "|"), ("reduce_and", "&"), ("reduce_bool", "|"), ("mux", "?:"),
    ];
    // Yosys's own nets: `[$flatten\inst.]$op$file.sv:LINE$n_Y`
    let parts: Vec<&str> = sig.split('$').collect();
    if let Some(k) = parts.iter().position(|p| OPS.iter().any(|(o, _)| o == p)) {
        let sym = OPS.iter().find(|(o, _)| *o == parts[k]).map(|(_, s)| *s).unwrap_or(parts[k]);
        let loc = parts.get(k + 1).and_then(|f| f.rsplit_once(':'));
        if let Some((file, line)) = loc
            && let Some(e) = read(file).and_then(|t| source_expr(&t, line.parse().ok()?, sym))
        {
            return e;
        }
        // where it is, when the source text is unreadable or too long: `!= (ControlUnit.sv:108)`
        return match loc {
            Some((file, line)) => {
                let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
                format!("{sym} ({name}:{line})")
            }
            None => format!("{sym} (unknown line)"),
        };
    }
    // a named signal, possibly inside a flattened instance: `\MCU.CU_FSM.CU_INT` → `CU_INT`
    let named = sig.trim_start_matches('\\');
    named.rsplit('.').next().unwrap_or(named).to_string()
}

/// An input pattern (`--1`, highest input first) as a condition over the inputs' names.
fn condition(pattern: &str, names: &FsmNames) -> String {
    let n = pattern.len();
    let terms: Vec<String> = pattern
        .chars()
        .enumerate()
        .filter(|(j, c)| *c != '-' && !names.is_reset(n - 1 - j))
        .map(|(j, c)| {
            let name = names.inputs.get(n - 1 - j).cloned().unwrap_or_else(|| format!("in{}", n - 1 - j));
            // an expression keeps its own grouping: `not (a || b)`
            let name = if name.contains(' ') { format!("({name})") } else { name };
            if c == '1' { name } else { format!("not {name}") }
        })
        .collect();
    terms.join(" and ")
}

pub fn kiss2_dot(kiss: &str, name: &str, names: &FsmNames) -> String {
    let mut reset = None;
    let mut edges: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut states = BTreeSet::new();
    for line in kiss.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(r) = line.strip_prefix(".r") {
            let r = r.trim();
            reset = Some(names.state(r));
            continue;
        }
        if line.starts_with('.') {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 {
            continue;
        }
        let input = f[0];
        // the reset input is drawn as the double circle, not as a condition on every edge
        let n = input.len();
        if input.chars().enumerate().any(|(j, c)| c == '1' && names.is_reset(n - 1 - j)) {
            continue;
        }
        let state = |s: &str| names.state(s);
        let (cur, next) = (state(f[1]), state(f[2]));
        states.insert(cur.clone());
        states.insert(next.clone());
        edges.entry((cur, next)).or_default().push(condition(input, names));
    }
    let mut dot = format!("digraph \"{name}\" {{\n  rankdir=LR; node [shape=circle, fontname=\"sans-serif\"]; edge [fontname=\"sans-serif\", fontsize=11];\n");
    for s in &states {
        let shape = if reset.as_deref() == Some(s) { " [shape=doublecircle]" } else { "" };
        dot.push_str(&format!("  \"{s}\"{shape};\n"));
    }
    for ((a, b), labels) in edges {
        // an unconditional transition has no label; alternatives are listed one per line
        let alts: Vec<String> = labels.iter().filter(|l| !l.is_empty()).cloned().collect::<BTreeSet<_>>().into_iter().collect();
        let label = if labels.iter().any(|l| l.is_empty()) { String::new() } else { alts.join("\\nor ") };
        dot.push_str(&format!("  \"{a}\" -> \"{b}\" [label=\"{label}\"];\n"));
    }
    dot.push_str("}\n");
    dot
}

fn yosys(home: &ShortshiftHome, project: &Path, script: &str) -> Result<(), String> {
    let code = crate::run::run(home, project, &["yosys".into(), "-q".into(), "-p".into(), script.into()])?;
    if code == 0 { Ok(()) } else { Err(format!("Yosys stopped (exit {code}); its messages are above")) }
}

fn dot(home: &ShortshiftHome, project: &Path, src: &str, out: &str) -> Result<(), String> {
    let code = crate::run::run(home, project, &["dot".into(), "-Tsvg".into(), "-o".into(), out.into(), src.into()])?;
    if code == 0 { Ok(()) } else { Err(format!("Graphviz could not draw {src} (exit {code})")) }
}

/// Draw `view` for the project; returns the SVG files written.
/// `top`: draw this module (and what it instantiates) instead of the project's top; all
/// project sources are still read, so its submodules resolve.
pub fn view(home: &ShortshiftHome, project: &Path, view: &str, top: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let project = std::fs::canonicalize(project).map_err(|e| format!("cannot resolve {}: {e}", project.display()))?;
    let decl = DesignDecl::load(&project)?;
    let top = top.map(str::to_string).unwrap_or_else(|| decl.top.clone());
    if !top.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return Err(format!("{top}: not a module name"));
    }
    let read = read_script(&decl.sources)?;
    for s in &decl.sources {
        if !project.join(s).exists() {
            return Err(format!("{s} is missing (if a `prepare` step makes it, run `shortshift build` once first)"));
        }
    }
    let dir = project.join("build/views");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let rel = |name: &str| format!("build/views/{name}");
    match view {
        "schematic" | "synth" | "blocks" => {
            let name = format!("{view}-{top}");
            yosys(home, &project, &show_script(view, &read, &top, &rel(&format!(".{name}"))).unwrap())?;
            let raw = dir.join(format!(".{name}.dot"));
            let text = std::fs::read_to_string(&raw).map_err(|e| format!("{}: {e}", raw.display()))?;
            std::fs::write(&raw, readable_dot(&text)).map_err(|e| e.to_string())?;
            dot(home, &project, &rel(&format!(".{name}.dot")), &rel(&format!("{name}.svg")))?;
            let _ = std::fs::remove_file(&raw);
            Ok(vec![dir.join(format!("{name}.svg"))])
        }
        "deps" => {
            yosys(home, &project, &format!("{read}hierarchy -top {top}; proc; write_json {}", rel(".deps.json")))?;
            let json = std::fs::read_to_string(dir.join(".deps.json")).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(dir.join(".deps.json"));
            std::fs::write(dir.join(".deps.dot"), deps_dot(&json, &top)?).map_err(|e| e.to_string())?;
            let out = format!("deps-{top}.svg");
            dot(home, &project, &rel(".deps.dot"), &rel(&out))?;
            let _ = std::fs::remove_file(dir.join(".deps.dot"));
            Ok(vec![dir.join(out)])
        }
        "fsm" => {
            // Yosys writes one KISS2 file per FSM into its working folder (it ignores `-o` when
            // there is more than one), so it runs inside build/views/.fsm, removed afterwards
            let work = dir.join(".fsm");
            let _ = std::fs::remove_dir_all(&work);
            std::fs::create_dir_all(&work).map_err(|e| format!("cannot create {}: {e}", work.display()))?;
            let abs: Vec<String> = decl.sources.iter().map(|s| project.join(s).display().to_string()).collect();
            let script = format!(
                "{}hierarchy -top {top}; proc; flatten; write_json fsm.json; setattr -unset init; \
                 opt -nodffe -nosdff; fsm -nomap -norecode; tee -q -o fsm-info.txt fsm_info; fsm_export -origenc",
                read_script(&abs)?
            );
            let cmd = ["sh", "-c", "cd \"$1\" && exec yosys -q -p \"$2\"", "sh"].iter().map(|s| s.to_string())
                .chain([work.display().to_string(), script]).collect::<Vec<_>>();
            let code = crate::run::run(home, &project, &cmd)?;
            let result = (|| {
                if code != 0 {
                    return Err(format!("Yosys stopped (exit {code}); its messages are above"));
                }
                let info = std::fs::read_to_string(work.join("fsm-info.txt")).unwrap_or_default();
                let json = std::fs::read_to_string(work.join("fsm.json")).unwrap_or_default();
                let mut kiss: Vec<PathBuf> = std::fs::read_dir(&work).map_err(|e| e.to_string())?
                    .flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "kiss2")).collect();
                kiss.sort();
                if kiss.is_empty() {
                    return Err("Yosys found no state machine it can extract. It needs a state register \
                                updated by a case statement on that register; see \
                                https://yosyshq.readthedocs.io/projects/yosys/en/latest/cmd/fsm_detect.html"
                        .to_string());
                }
                let mut out = Vec::new();
                for k in kiss {
                    let file = k.file_name().unwrap().to_string_lossy().into_owned();
                    // the info section of this FSM: the one whose state wire the file names
                    let section = fsm_sections(&info).into_iter().find(|(wire, _)| file.contains(wire.as_str()));
                    let (wire, names) = match section {
                        Some((wire, text)) => (wire.clone(), FsmNames::read_in(&text, &json, &top, &|f| {
                            let p = Path::new(f);
                            std::fs::read_to_string(if p.is_absolute() { p.to_path_buf() } else { project.join(p) }).ok()
                        })),
                        None => (file.trim_end_matches(".kiss2").to_string(), FsmNames::default()),
                    };
                    let mut names = names;
                    if names.states.is_empty() {
                        let files: Vec<(String, String)> = decl.sources.iter()
                            .filter_map(|f| Some((f.clone(), std::fs::read_to_string(project.join(f)).ok()?))).collect();
                        names.states = source_enum(&files, &wire);
                    }
                    let text = std::fs::read_to_string(&k).map_err(|e| e.to_string())?;
                    let stem = format!("fsm-{}", wire.replace(['\\', '$', '/'], ""));
                    std::fs::write(work.join(format!("{stem}.dot")), kiss2_dot(&text, &wire, &names)).map_err(|e| e.to_string())?;
                    dot(home, &project, &rel(&format!(".fsm/{stem}.dot")), &rel(&format!("{stem}.svg")))?;
                    out.push(dir.join(format!("{stem}.svg")));
                }
                Ok(out)
            })();
            let _ = std::fs::remove_dir_all(&work);
            result
        }
        other => Err(format!("unknown view {other}; one of: {}", VIEWS.join(", "))),
    }
}

#[cfg(test)]
#[path = "tests/views_tests.rs"]
mod tests;
