//! design_decl tests — the strict declaration contract.

use super::*;

const GOOD: &str = r#"
[design]
top = "t"
sources = ["a.sv", "b.v"]
xdc = "basys3.xdc"
plan = "split_flow.json"
prepare = "gen_farm.py"
[params]
core = { default = "otter", choices = ["otter", "hazard3"] }
n = { default = "4" }
"#;

#[test]
fn parses_full_declaration_with_part_default() {
    let d = DesignDecl::parse(GOOD, "x").unwrap();
    assert_eq!(d.top, "t");
    assert_eq!(d.part, DEFAULT_PART);
    assert_eq!(d.plan.as_deref(), Some("split_flow.json"));
    assert_eq!(d.params.len(), 2);
}

#[test]
fn unknown_keys_are_hard_errors() {
    let err = DesignDecl::parse(
        "[design]\ntop = \"t\"\nsources = [\"a.v\"]\ntopp = \"typo\"\n",
        "x",
    )
    .unwrap_err();
    assert!(
        err.contains("topp") || err.contains("unknown field"),
        "{err}"
    );
}

#[test]
fn missing_design_block_and_empty_sources_error() {
    let err = DesignDecl::parse("[toolchain]\nname = \"opensstore\"\n", "x").unwrap_err();
    assert!(err.contains("[design]"), "{err}");
    let err = DesignDecl::parse("[design]\ntop = \"t\"\nsources = []\n", "x").unwrap_err();
    assert!(err.contains("sources is empty"), "{err}");
}

#[test]
fn pre_m2_blocks_are_tolerated() {
    let text = format!("{GOOD}\n[toolchain]\nname = \"opensstore\"\n[build]\nflow = \"x\"\n");
    DesignDecl::parse(&text, "x").unwrap();
}

#[test]
fn param_resolution_defaults_validates_and_refuses_unknowns() {
    let d = DesignDecl::parse(GOOD, "x").unwrap();
    let r = d.resolve_params(&BTreeMap::new()).unwrap();
    assert_eq!(r["core"], "otter");
    assert_eq!(r["n"], "4");
    let ov: BTreeMap<_, _> = [("core".to_string(), "hazard3".to_string())].into();
    assert_eq!(d.resolve_params(&ov).unwrap()["core"], "hazard3");
    let bad: BTreeMap<_, _> = [("core".to_string(), "sparc".to_string())].into();
    assert!(d.resolve_params(&bad).unwrap_err().contains("choices"));
    let unk: BTreeMap<_, _> = [("turbo".to_string(), "1".to_string())].into();
    assert!(d.resolve_params(&unk).unwrap_err().contains("turbo"));
}

#[test]
fn default_outside_choices_is_a_declaration_error() {
    let err = DesignDecl::parse(
        "[design]\ntop=\"t\"\nsources=[\"a.v\"]\n[params]\nx = { default = \"z\", choices = [\"a\"] }\n",
        "x",
    )
    .unwrap_err();
    assert!(err.contains("not among its choices"), "{err}");
}

#[test]
fn yosys_flags_parse_normalized_and_reject_shell_syntax() {
    let base = "[design]\ntop = \"t\"\nsources = [\"a.v\"]\n";
    let d = DesignDecl::parse(&format!("{base}[yosys]\nflags = \"  -nodsp   -noclkbuf \"\n"), "t").unwrap();
    assert_eq!(d.yosys_flags.as_deref(), Some("-nodsp -noclkbuf"));
    assert!(DesignDecl::parse(&format!("{base}[yosys]\nflags = \"\"\n"), "t").unwrap().yosys_flags.is_none());
    assert!(DesignDecl::parse(base, "t").unwrap().yosys_flags.is_none());
    assert!(DesignDecl::parse(&format!("{base}[yosys]\nflags = \"-nodsp; rm\"\n"), "t").is_err());
    assert!(DesignDecl::parse(&format!("{base}[yosys]\nflag = \"-nodsp\"\n"), "t").is_err());
}

// ---- shortshift.schema.json: what editors check shortshift.toml against ----

/// The schema's JSON, as shipped.
fn schema() -> serde_json::Value {
    serde_json::from_str(crate::SHORTSHIFT_SCHEMA).expect("shortshift.schema.json is JSON")
}

/// The draft-07 subset the schema uses: type, enum, properties, required,
/// additionalProperties (bool or schema), items. Returns the first violation.
fn check(v: &toml::Value, s: &serde_json::Value, at: &str) -> Result<(), String> {
    if let Some(e) = s.get("enum").and_then(|e| e.as_array()) {
        let ok = v.as_str().is_some_and(|x| e.iter().any(|y| y.as_str() == Some(x)));
        return if ok { Ok(()) } else { Err(format!("{at}: {v} is not one of {e:?}")) };
    }
    match s.get("type").and_then(|t| t.as_str()) {
        Some("string") if !v.is_str() => return Err(format!("{at}: expected a string")),
        Some("array") => {
            let a = v.as_array().ok_or(format!("{at}: expected an array"))?;
            for (i, x) in a.iter().enumerate() {
                check(x, &s["items"], &format!("{at}[{i}]"))?;
            }
        }
        Some("object") => {
            let t = v.as_table().ok_or(format!("{at}: expected a table"))?;
            for r in s.get("required").and_then(|r| r.as_array()).into_iter().flatten() {
                let r = r.as_str().unwrap();
                if !t.contains_key(r) {
                    return Err(format!("{at}: missing {r}"));
                }
            }
            for (k, x) in t {
                match s.get("properties").and_then(|p| p.get(k)) {
                    Some(ps) => check(x, ps, &format!("{at}.{k}"))?,
                    None => match s.get("additionalProperties") {
                        Some(serde_json::Value::Bool(false)) => return Err(format!("{at}: unknown key {k}")),
                        Some(ps @ serde_json::Value::Object(_)) => check(x, ps, &format!("{at}.{k}"))?,
                        _ => {}
                    },
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
fn the_examples_validate_against_the_schema() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut n = 0;
    for e in std::fs::read_dir(&root).unwrap().flatten() {
        let f = e.path().join("shortshift.toml");
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let v: toml::Value = toml::from_str(&text).unwrap();
        check(&v, &schema(), "shortshift.toml").unwrap_or_else(|err| panic!("{}: {err}", f.display()));
        n += 1;
    }
    assert!(n >= 3, "found {n} example tomls");
}

#[test]
fn the_schema_flags_what_the_parser_rejects() {
    let s = schema();
    // wrong key, wrong type, wrong tool: the parser rejects each, and so does the schema
    for bad in [
        "[design]\ntop = \"t\"\nsources = [\"a.v\"]\nsoruces = [\"b.v\"]\n",
        "[design]\ntop = \"t\"\nsources = \"a.v\"\n",
        "[design]\ntop = \"t\"\nsources = [\"a.v\"]\n[sim]\ntop = \"tb\"\ntool = \"modelsim\"\n",
        "[desgin]\ntop = \"t\"\n",
    ] {
        let v: toml::Value = toml::from_str(bad).unwrap();
        assert!(check(&v, &s, "f").is_err(), "schema accepts:\n{bad}");
        let parsed = DesignDecl::parse(bad, "f").and_then(|_| DesignDecl::parse_sim(bad, "f").map(|_| ()));
        let sim_tool_ok = !bad.contains("modelsim"); // the tool is checked when sim runs
        assert!(parsed.is_err() || !sim_tool_ok, "parser accepts:\n{bad}");
    }
}

#[test]
fn every_key_the_parser_reads_is_in_the_schema() {
    // every field, set: the parser takes it, so the schema must too
    let full = "[design]\ntop = \"t\"\nsources = [\"a.v\"]\ndata = [\"m.mem\"]\nxdc = \"x.xdc\"\n\
                part = \"xc7a50tcpg236-1\"\nplan = \"p.json\"\nprepare = \"g.py\"\n\
                [sim]\ntop = \"tb\"\nsources = [\"tb.v\"]\ntool = \"verilator\"\nflags = [\"-DX\"]\n\
                [yosys]\nflags = \"-nodsp\"\n[params]\nn = { default = \"4\", choices = [\"4\", \"8\"] }\n";
    DesignDecl::parse(full, "f").unwrap();
    DesignDecl::parse_sim(full, "f").unwrap();
    let v: toml::Value = toml::from_str(full).unwrap();
    check(&v, &schema(), "f").unwrap();
}
