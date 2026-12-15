use super::*;

#[test]
fn sources_become_one_read_per_file_and_headers_are_skipped() {
    let s = read_script(&["a.v".into(), "b.sv".into(), "c.vh".into()]).unwrap();
    assert_eq!(s, "read_verilog -sv \"a.v\"; read_verilog -sv \"b.sv\"; ");
    assert!(read_script(&["x.vhd".into()]).is_err());
}

#[test]
fn each_drawn_view_shows_the_top_module() {
    for v in ["schematic", "synth", "blocks"] {
        let s = show_script(v, "R; ", "top", "build/views/x").unwrap();
        assert!(s.starts_with("R; ") && s.ends_with(" top") && s.contains("show -format dot -prefix build/views/x"), "{s}");
    }
    assert!(show_script("schematic", "", "t", "p").unwrap().contains("flatten"));
    assert!(!show_script("blocks", "", "t", "p").unwrap().contains("flatten"), "blocks keep the hierarchy");
    assert!(show_script("synth", "", "t", "p").unwrap().contains("synth_xilinx"));
    assert!(show_script("fsm", "", "t", "p").is_none());
}

#[test]
fn deps_list_each_instantiation_once_with_a_count() {
    let json = r#"{"modules": {
        "top": {"cells": {"u0": {"type": "fa"}, "u1": {"type": "fa"}, "g": {"type": "$and"}, "r": {"type": "rca4"}}},
        "rca4": {"cells": {"s0": {"type": "fa"}}},
        "fa": {"cells": {}}}}"#;
    let d = deps_dot(json, "top").unwrap();
    assert!(d.contains("\"top\" -> \"fa\" [label=\"×2\"]"), "{d}");
    assert!(d.contains("\"top\" -> \"rca4\";"), "{d}");
    assert!(d.contains("\"rca4\" -> \"fa\";"), "{d}");
    assert!(!d.contains("$and"), "primitive cells are not modules");
}

#[test]
fn a_kiss2_machine_becomes_a_state_graph() {
    let kiss = ".i 1\n.o 1\n.p 3\n.s 2\n.r s0\n0 s0 s0 0\n1 s0 s1 0\n- s1 s0 1\n";
    let d = kiss2_dot(kiss, "m", &FsmNames::default());
    assert!(d.contains("\"s0\" [shape=doublecircle]"), "the reset state is marked: {d}");
    assert!(d.contains("\"s0\" -> \"s1\" [label=\"in0\"]"), "{d}");
    assert!(d.contains("\"s1\" -> \"s0\" [label=\"\"]"), "an unconditional edge has no label: {d}");
}

#[test]
fn parameterized_copies_show_their_module_name() {
    let json = r#"{"modules": {"top": {"cells": {"u": {"type": "$paramod$09ed\\uart_rx"}}}, "$paramod$09ed\\uart_rx": {"cells": {}}}}"#;
    let d = deps_dot(json, "top").unwrap();
    assert!(d.contains("[label=\"uart_rx\"]"), "{d}");
}

#[test]
fn slices_name_the_signals_they_join() {
    let dot = r#"digraph "x" {
n1 [ shape=octagon, label="led", color="black" ];
n2 [ shape=octagon, label="sw", color="black" ];
c8 [ shape=record, label="{{<p3> a|<p4> b}|adder\nrca4|{<p6> cout}}",  ];
x0 [ shape=record, style=rounded, label="<s0> 0:0 - 4:4 ", color="black" ];
c8:p6:e -> x0:w [arrowhead=odiamond, label=""];
x0:s0:e -> n1:w [color="black", label=""];
x3 [ shape=record, style=rounded, label="<s0> 7:4 - 3:0 ", color="black" ];
n2:e -> x3:s0:w [color="black", label=""];
x3:e -> c8:p4:w [arrowhead=odiamond, label=""];
}"#;
    let r = readable_dot(dot);
    assert!(r.contains("label=\"<s0> adder.cout[0] → led[4]\""), "{r}");
    assert!(r.contains("label=\"<s0> sw[7:4] → adder.b[3:0]\""), "{r}");
}

#[test]
fn fsm_states_and_conditions_get_their_names() {
    let info = r"  Information on FSM $fsm$\state$69 (\state):
  Input signals:
    0: \CU_RESET
    1: $ne$ControlUnit.sv:108$34_Y
    2: \CU_INT
  Output signals:
";
    let json = r#"{"modules": {"cu": {"netnames": {"state": {"attributes": {"enum_value_00": "\\FETCH", "enum_value_01": "\\EXECUTE"}}}}}}"#;
    let n = FsmNames::read_in(info, json, "cu", &|_| None);
    assert_eq!(n.inputs, ["CU_RESET", "!= (ControlUnit.sv:108)", "CU_INT"]);
    assert_eq!(n.states.get("00").map(String::as_str), Some("FETCH"));
    let kiss = ".i 3\n.o 1\n.r 00\n--1 00 00 0\n100 01 00 0\n0-0 01 01 0\n";
    let d = kiss2_dot(kiss, "cu", &n);
    assert!(d.contains("\"FETCH\" [shape=doublecircle]"), "{d}");
    assert!(!d.contains("CU_RESET"), "reset is the double circle, not a condition: {d}");
    assert!(d.contains("\"EXECUTE\" -> \"FETCH\" [label=\"CU_INT and not (!= (ControlUnit.sv:108))\"]"), "{d}");
    let two = format!("{info}  Information on FSM $fsm$\\b.st$9 (\\b.st):\n  Input signals:\n    0: \\go\n");
    let secs = fsm_sections(&two);
    assert_eq!(secs.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>(), ["state", "b.st"]);
}

#[test]
fn flattened_names_stay_readable() {
    assert_eq!(signal_name_in(r"$flatten\MCU.CU_FSM.$ne$ControlUnit.sv:108$34_Y", &|_| None), "!= (ControlUnit.sv:108)");
    assert_eq!(signal_name_in(r"\MCU.CU_FSM.CU_INT", &|_| None), "CU_INT");
    assert_eq!(signal_name_in(r"\CU_RESET", &|_| None), "CU_RESET");
}

#[test]
fn conditions_read_as_the_source_wrote_them() {
    let src = "x\n    if (CU_OPCODE != LOAD) begin // comment\n      if (CU_INT || CU_prevINT) state <= INTER;\n  assign y = a == b;\n";
    assert_eq!(source_expr(src, 2, "!=").as_deref(), Some("CU_OPCODE != LOAD"));
    assert_eq!(source_expr(src, 3, "||").as_deref(), Some("CU_INT || CU_prevINT"));
    assert_eq!(source_expr(src, 4, "==").as_deref(), Some("a == b"));
    let read = |f: &str| (f == "/p/cu.sv").then(|| src.to_string());
    assert_eq!(signal_name_in(r"$flatten\MCU.CU_FSM.$ne$/p/cu.sv:2$34_Y", &read), "CU_OPCODE != LOAD");
    assert_eq!(signal_name_in(r"$ne$/other.sv:2$1_Y", &read), "!= (other.sv:2)", "an unreadable file falls back to the line");
}

#[test]
fn states_match_their_enum_by_number() {
    let mut n = FsmNames::default();
    n.states.insert("00000000000000000000000000000001".into(), "OUTPUT_WORD".into());
    n.states.insert("00000000000000000000000000000000".into(), "WAIT_RX_BYTE".into());
    assert_eq!(n.state("1"), "OUTPUT_WORD");
    assert_eq!(n.state("000000000"), "WAIT_RX_BYTE");
    assert_eq!(n.state("11"), "11");
}

#[test]
fn untyped_enums_are_read_from_the_source() {
    let rx = ("uart_rx_word.sv".to_string(), "module uart_rx_word; enum {\n WAIT_RX_BYTE, // idle\n OUTPUT_WORD\n } state; endmodule".to_string());
    let tx = ("uart_tx_word.sv".to_string(), "module uart_tx_word; enum { IDLE, SEND = 3, DONE = 2'b10 } state, other; endmodule".to_string());
    let files = vec![rx, tx];
    let m = source_enum(&files, "MCU.programmer.uart_rx_word.state");
    assert_eq!(m.get("0").map(String::as_str), Some("WAIT_RX_BYTE"));
    assert_eq!(m.get("1").map(String::as_str), Some("OUTPUT_WORD"));
    let m = source_enum(&files, "MCU.programmer.uart_tx_word.state");
    assert_eq!((m.get("11").map(String::as_str), m.get("10").map(String::as_str)), (Some("SEND"), Some("DONE")));
    let mut n = FsmNames::default();
    n.states = m;
    assert_eq!(n.state("00000000000000000000000000000011"), "SEND");
    let d = kiss2_dot(".i 1\n.o 1\n.r 00\n0 00 11 0\n", "t", &FsmNames { inputs: vec!["a || b".into()], ..n });
    assert!(d.contains("not (a || b)"), "{d}");
}

