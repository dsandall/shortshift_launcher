use super::*;

#[test]
fn assignments_preserve_values_and_reject_ambiguous_names() {
    assert_eq!(
        assignments(&["n=2=3".into()], "--param").unwrap()["n"],
        "2=3"
    );
    for values in [vec!["n=2", "n=3"], vec!["=2"], vec!["n"]] {
        let values = values.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert!(
            assignments(&values, "--param")
                .unwrap_err()
                .contains("--param")
        );
    }
}

#[test]
fn openxc7_collect_accepts_defaults_and_refuses_every_unsupported_axis() {
    Openxc7CollectOptions::default().validate().unwrap();
    let params = vec!["n=2".into()];
    let knobs = vec!["margin=2".into()];
    for (options, flag) in [
        (
            Openxc7CollectOptions {
                params: &params,
                ..Default::default()
            },
            "--param",
        ),
        (
            Openxc7CollectOptions {
                knobs: &knobs,
                ..Default::default()
            },
            "--knob",
        ),
        (
            Openxc7CollectOptions {
                floorplan: Some("f.json"),
                ..Default::default()
            },
            "--floorplan",
        ),
        (
            Openxc7CollectOptions {
                fp_scope: Some("union"),
                ..Default::default()
            },
            "--fp-scope",
        ),
        (
            Openxc7CollectOptions {
                only: Some("monolithic"),
                ..Default::default()
            },
            "--only",
        ),
        (
            Openxc7CollectOptions {
                remeasure: true,
                ..Default::default()
            },
            "--remeasure",
        ),
        (
            Openxc7CollectOptions {
                oracle_jobs: Some(4),
                ..Default::default()
            },
            "--oracle-jobs",
        ),
    ] {
        let err = options.validate().unwrap_err();
        assert!(err.contains(flag), "{err}");
    }
}

#[test]
fn openxc7_collect_only_names_its_engine() {
    use crate::chipdb::Family;
    assert_eq!(Openxc7CollectOptions::default().family(), Family::Himbaechel);
    for (only, family) in [("openxc7", Family::Himbaechel), ("legacy", Family::Legacy)] {
        let o = Openxc7CollectOptions { only: Some(only), ..Default::default() };
        o.validate().unwrap();
        assert_eq!(o.family(), family);
    }
}
