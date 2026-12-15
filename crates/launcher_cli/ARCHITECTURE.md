# shortshift launcher architecture

How the launcher is put together today.


## Responsibilities

| Component | Owns |
|---|---|
| `src/main.rs` | CLI dispatch, build execution, post-build recording |
| `src/lib.rs` | The home, support-file unpacking, toolchain discovery, defaults, source bootstrap |
| `src/cli_options.rs` | The shared option table (build knobs and their environment variables) |
| `src/design_decl.rs` | Strict project declarations and parameter resolution |
| `src/arbitrate.rs` | Prepare hooks and pure composition of Make arguments |
| `src/images.rs` | Image pins, install/pull/build, install markers, the host workspace |
| `src/opensstore_driver.rs` | opensstore runtime configuration and execution (in-image or host) |
| `src/toolchain_stubs/` | Per-toolchain install helpers (`vivado`, `openxc7`, `opensstore`) |
| `src/run.rs`, `src/flash.rs` | `shortshift run` and `shortshift flash` (openFPGALoader with any board or cable; Basys3 35t/50t IDCODE patch) |
| `src/chipdb.rs` | Chipdb packages: devices outside the base image, built from `images/chipdb` and unpacked into the home |
| `src/part.rs` | What a part names: its 7-series family, and which toolchains build it (opensstore: all but Kintex-7) |
| `src/bitfix.rs` | Part-specific bitstream fixes the open flow needs (`shortshift bitfix`; the XC7K480T startup bit) |
| `src/doctor.rs` | Machine checks and fixes |
| `src/release.rs`, `src/update.rs`, `src/uninstall.rs` | Versions and the release layout; `shortshift update` (launcher, then the repin); `shortshift uninstall` |
| `src/vault/`, `src/store_cache.rs` | Design/build identity, observations, pinning, export; cache-state labels; the adapter client (`vault/adapter.rs`) |
| `src/fs_state.rs` | Directory locks and atomic writes |
| `../windows_exe/` | `shortshift.exe`: WSL setup and the forwarder (separate crate) |


The launcher links two crates from this repo: `crates/svelab` (semantic HDL fingerprinting
and hashing) and `crates/shortshift-contract` (the `runtime.toml` execution config and the
adapter protocol). It links no opensstore code. opensstore describes its options and
attests each build through `sstore vault describe|point` (`src/vault/adapter.rs`); the
launcher hashes and stores the answers.

The split-flow compiler is a fork of openXC7's legacy `nextpnr-xilinx`, not modern
nextpnr's Himbächel backend. v1 keeps that base.

## Build path

`shortshift build` resolves an installed toolchain and a project directory, reads
`shortshift.toml [design]`, resolves `[params]`, and runs the optional prepare hook.
Prepare writes `build/prepared.toml`; its declared outputs overlay the input
declaration.

`arbitrate::compose` returns a `BuildPlan`: Make files, target, and variable
assignments. The launcher invokes Make with explicit `-f` files, so the example's
Makefile is outside this path. opensstore additionally writes `build/runtime.toml`
(the contract type) and passes it through `SSTORE_RUNTIME_CONFIG`. With an image
install every opensstore flow runs inside the image; `[execution] in_image_id` stands in
for the host's `docker image inspect` in build keys, so an in-image build keys the same as
a host build of that image.

| Toolchain | Build flows |
|---|---|
| `openxc7` | Its monolithic flow (the launcher default) |
| `opensstore` | `bind` (default); `gens` and `mono-fp` are advanced split points, while `mono` is an explicit comparison/debug flow |
| `vivado` | Its native flow |


`mono-fp` requires `--fp-scope union|per-gen`. Floorplans are addressed by normalized
content, not the CLI path. Build knobs come from the shared option table and their
environment variables; opensstore rejects `--make-arg SPLIT_BIND_…` overrides because
they would bypass the launcher's option-point derivation. `[yosys] flags` reaches every
yosys flow and is part of the build's option point.

A toolchain manifest (`toolchain.toml`) declares how the toolchain is installed. Manifest
`[entry]` and `flavor` fields are rejected: the launcher never runs manifest-declared
build scripts.

Legacy project `[toolchain]`, `[build]`, and `[profile]` sections produce warnings.
They do not select a toolchain, change a flow, or configure routing. The CLI,
`[design]`, `[params]`, and the option-table environment are the active inputs.

## Home and installation

`SHORTSHIFT_HOME` defaults to `~/.shortshift`, a plain directory. The launcher embeds its
support files (image pins, make layers, STA scripts, report parsers, examples; see
`build.rs`) and unpacks them there whenever its copy differs, guarded by a stamp. A home
that is a git checkout of this repo (`SHORTSHIFT_HOME=<clone>`) uses its own files
instead: the opt-in checkout mode for developers. Toolchains and add-ons live at
`modules/<name>`.

Image pins live in `modules/images.toml`; `modules/images.local.toml` holds per-user
overrides the launcher never writes, so they survive upgrades. `shortshift install <tc>`
loads the pin's tarball for docker's architecture (from the home's `image-cache/`, else
downloaded from the release; `image_tarball.rs`), else pulls `ref@digest`, or builds it
with `--build-image`, and records its image ID in
`manager/<tc>/image.toml`; builds run that exact image. For opensstore it
also unpacks a static `sstore` and the make layer into the host workspace for host-side
steps (`vault collect`, the STA oracle).

A developer source install (`install opensstore --source`) first makes the home a
checkout. That bootstrap is serialized and records its repository/ref in
`.shortshift/manager/bootstrap.json` (a checkout home keeps state in a hidden `.shortshift/`) before initializing Git, so a failed fetch can be
retried with the same request; it never overwrites an existing checkout or colliding
files. The install counts as complete only once `.shortshift/manager/<tc>/source.toml`
is written after the source build succeeds. The default toolchain lives in `default`.
Manager state stays out of tracked trees.

## Updates and uninstall

What `update` and `uninstall` do, on Linux and Windows, is in
[`guides/reference.md`](../../guides/reference.md#updating-and-uninstalling); the
mechanics are in the headers of `update.rs`, `uninstall.rs`, `release.rs` (the release
layout) and `windows_exe/src/lifecycle.rs`.

## Vault and compiler cache

| Location within a project | Meaning |
|---|---|
| `build/` | Regenerable compiler scratch and current output |
| `.sstore/` | Compiler action cache, gen implementations, bind packages |
| `.vault/<logical_design_id>/` | Recorded identity, measurements, pinned evidence |
| `out/<floorplan>/<mode>/` | Exported deliverables |

Identity JSON may be repeated only with identical bytes. Design parameter annotations
compare semantically. Runtime measurements are separate files, with a numeric suffix
for same-millisecond collisions. Oracle histories merge new observations without
discarding previous readings.

Writers hold an OS file lock while reading and updating each destination directory.
Complete JSON is written to a temporary file, synced, and renamed into place.
Readers ignore lock and temporary files.

The build dispatcher records successes and failures after execution. Every runtime row
carries a `machine` listing (OS, distro, kernel, arch, CPU, logical CPUs, memory, WSL)
instead of a hostname; compare runtimes by filtering on it. Cache state (cold or warm)
rides each runtime row as provenance and is not part of the build identity. opensstore
collection supports its declared parameter/option sweep; openxc7 collection supports its
default monolithic configuration and rejects unsupported options before starting tools.

`shortshift vault export` is the authoritative projection of the vault for other tools;
keep identity derivation there.


## Tests

`cargo test` runs the launcher's tests (in `src/tests/`, per the repo rules) and the
Windows crate's. The opensstore engine, its Python helpers and the floorplan editor are
tested in the opensstore repo. Real builds and hardware runs are separate from unit tests.


## Names

- `shortshift`: the launcher, this repository, and the project file.
- `opensstore`: the split-flow toolchain and its repository, and its Make targets
  (`opensstore-bind`, …), environment variables (`OPENSSTORE_*`) and build directories
  (`build/opensstore-*`).
- `sstore`: opensstore's engine binary (and its `SSTORE_*` variables).



