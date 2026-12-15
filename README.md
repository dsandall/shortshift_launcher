<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/shortshift-lockup-on-dark.svg">
    <img src="assets/logo/shortshift-lockup.svg" alt="shortshift" width="420">
  </picture>
</p>

shortshift installs FPGA toolchains, versions your bitstreams, and simulates or flashes
your FPGA. The installer gets you set up with shortshift in the terminal, a code editor,
and a waveform viewer. Xilinx 7-series (Basys3); Linux and Windows (through WSL2).

> **Status: pre-release.**

## Install

Linux:

```console
~ $ curl -fsSL https://shortshift.doubularity.dev | sh
```

Windows (PowerShell):

```console
PS> irm https://shortshift.doubularity.dev | iex
```

Or download the installer from [shortshift.doubularity.dev](https://shortshift.doubularity.dev).

## For contributors

[`crates/launcher_cli/ARCHITECTURE.md`](crates/launcher_cli/ARCHITECTURE.md) (how the launcher is put together),
[`AGENTS.md`](AGENTS.md) (rules and commit convention).

## License

MIT. Third-party designs and tools keep their own licenses:
[`THIRD_PARTY.md`](THIRD_PARTY.md) (with where this repository came from).
