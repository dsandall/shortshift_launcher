//! The `sources` lists of shortshift.toml: plain files, globs (`src/*.sv`, `rtl/**/*.v`) and
//! folders (`src/`, every .v/.sv/.vh/.svh inside), expanded in one place, then put in an
//! order the tools accept: a SystemVerilog package before every file that uses it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const HDL: [&str; 4] = ["v", "sv", "vh", "svh"];

fn is_hdl(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| HDL.contains(&e.to_ascii_lowercase().as_str()))
}

fn has_wildcard(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// One path segment against a pattern segment: `*` any run, `?` one character.
fn seg_match(pat: &[u8], s: &[u8]) -> bool {
    match (pat.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => seg_match(&pat[1..], s) || (!s.is_empty() && seg_match(pat, &s[1..])),
        (Some(b'?'), Some(_)) => seg_match(&pat[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => seg_match(&pat[1..], &s[1..]),
        _ => false,
    }
}

/// A relative path (`/`-separated) against a pattern; `**` matches any number of folders.
pub fn path_match(pat: &[&str], path: &[&str]) -> bool {
    match pat.first() {
        None => path.is_empty(),
        Some(&"**") => (0..=path.len()).any(|k| path_match(&pat[1..], &path[k..])),
        Some(p) => !path.is_empty() && seg_match(p.as_bytes(), path[0].as_bytes()) && path_match(&pat[1..], &path[1..]),
    }
}

/// Every file under `dir`, as paths relative to `root`, sorted.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "build" {
            continue; // shortshift's own output and hidden folders are never sources
        }
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Expand globs and folders; plain names pass through (a `prepare` step may still make
/// them). Each file appears once, at its first mention. A glob or folder that matches no
/// HDL file is an error naming it.
pub fn expand(project: &Path, entries: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut all: Option<Vec<String>> = None;
    for e in entries {
        let trimmed = e.trim_end_matches('/');
        let is_dir = e.ends_with('/') || (!has_wildcard(e) && project.join(e).is_dir());
        let found: Vec<String> = if is_dir {
            let mut v = Vec::new();
            walk(project, &project.join(trimmed), &mut v);
            // headers come in through `include, so a folder brings only .v and .sv
            v.retain(|f| is_hdl(Path::new(f)) && !f.ends_with(".vh") && !f.ends_with(".svh"));
            if v.is_empty() {
                return Err(format!("sources: folder {e} has no .v/.sv files"));
            }
            v
        } else if has_wildcard(e) {
            let files = all.get_or_insert_with(|| {
                let mut v = Vec::new();
                walk(project, project, &mut v);
                v
            });
            let pat: Vec<&str> = e.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
            let v: Vec<String> = files.iter().filter(|f| path_match(&pat, &f.split('/').collect::<Vec<_>>())).cloned().collect();
            if v.is_empty() {
                return Err(format!("sources: {e} matches no files"));
            }
            v
        } else {
            vec![e.clone()]
        };
        for f in found {
            if seen.insert(f.clone()) {
                out.push(f);
            }
        }
    }
    Ok(out)
}

/// The text with `//` and `/* */` comments and string literals blanked.
pub(crate) fn strip_comments(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            out.push(' ');
        } else if b[i] == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            out.push_str("\"\"");
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

fn ident_end(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
        i += 1;
    }
    i
}

/// (packages a file defines, packages it uses).
pub fn package_refs(text: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let t = strip_comments(text);
    let b = t.as_bytes();
    let (mut defs, mut uses) = (BTreeSet::new(), BTreeSet::new());
    let mut i = 0;
    while i < b.len() {
        if !(b[i].is_ascii_alphabetic() || b[i] == b'_') || (i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'$' || b[i - 1] == b'`')) {
            i += 1;
            continue;
        }
        let end = ident_end(b, i);
        let word = &t[i..end];
        let mut j = end;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if word == "package" {
            let k = ident_end(b, j);
            if k > j {
                defs.insert(t[j..k].to_string());
            }
        } else if word != "endpackage" && b.get(j) == Some(&b':') && b.get(j + 1) == Some(&b':') {
            uses.insert(word.to_string()); // `pkg::name`, `import pkg::*`
        }
        i = end;
    }
    let uses = uses.difference(&defs).cloned().collect();
    (defs, uses)
}

/// Put each package's file before every file that uses it; everything else keeps its
/// order. Files that cannot be read (a `prepare` step makes them later) stay in place.
pub fn order(project: &Path, files: Vec<String>) -> Result<Vec<String>, String> {
    let refs: Vec<(BTreeSet<String>, BTreeSet<String>)> = files
        .iter()
        .map(|f| std::fs::read_to_string(project.join(f)).map(|t| package_refs(&t)).unwrap_or_default())
        .collect();
    let mut definer: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, (defs, _)) in refs.iter().enumerate() {
        for d in defs {
            definer.entry(d).or_insert(i);
        }
    }
    // stable topological order: repeatedly take the first file whose packages are placed
    let deps: Vec<BTreeSet<usize>> = refs
        .iter()
        .enumerate()
        .map(|(i, (_, uses))| uses.iter().filter_map(|u| definer.get(u.as_str()).copied()).filter(|&d| d != i).collect())
        .collect();
    let mut placed = vec![false; files.len()];
    let mut out = Vec::with_capacity(files.len());
    while out.len() < files.len() {
        let Some(next) = (0..files.len()).find(|&i| !placed[i] && deps[i].iter().all(|&d| placed[d])) else {
            let stuck: Vec<&str> = (0..files.len()).filter(|&i| !placed[i]).map(|i| files[i].as_str()).collect();
            return Err(format!("sources: these files use each other's packages in a cycle: {}", stuck.join(", ")));
        };
        placed[next] = true;
        out.push(files[next].clone());
    }
    Ok(out)
}

/// `expand`, then `order`.
pub fn resolve(project: &Path, entries: &[String]) -> Result<Vec<String>, String> {
    order(project, expand(project, entries)?)
}

#[cfg(test)]
#[path = "tests/sources_tests.rs"]
mod tests;
