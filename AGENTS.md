# AGENTS.md

## Rules

- Hardware-in-the-loop is the gate for any change that alters compilation output. A clean
  build or simulation is not validation.
- A ratio over a subset reports the subset size and the excluded count.
- Rust tests live in `src/tests/*.rs`. Source files carry only the `#[path]` redirect.
- Rust builds are debug by default.
- This repo is public. No hostnames, home paths, session links or private diary links.

## Docs

User docs are `README.md` and `guides/`; the site (`site/build.py`) renders the guides.
The plan, design notes and release checklist are kept outside this repository. A commit
that removes something on purpose (tool, feature, plan) says what, and why, in its body.

## Commit convention

Commits follow `KIND: scope: summary` (subject 72 characters or fewer).

Domain kind: `FLOW`. Changes to how a design is built through a flow: the vivado, openxc7
and opensstore adapters, example designs and corpus cases, and the STA oracle's flow
wiring.

Scopes: `launcher`, `vault`, `vivado`, `openxc7`, `opensstore`, `sta`, `examples`,
`corpus`, `ci`, `repo` (top-level licensing, packaging and README).
