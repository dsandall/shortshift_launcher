"""
Shared parsing logic for nextpnr-based toolchains (opensstore, openxc7).
"""

import re
import hashlib
import datetime
import json
import subprocess
from pathlib import Path


def get_nextpnr_version(binary=None, docker_image=None):
    """Query nextpnr-xilinx --version and extract the git hash."""
    try:
        if docker_image:
            cmd = ["docker", "run", "--rm", docker_image, "nextpnr-xilinx", "--version"]
        else:
            cmd = [binary or "nextpnr-xilinx", "--version"]
        r = subprocess.run(cmd, capture_output=True, text=True)
        out = r.stdout + r.stderr
        # Local:  "... (Version 0.8.2-73-gf681eb3a)"  → group after -g
        # Docker: "... (Version f681eb3a)"             → bare hex hash
        m = re.search(r'Version [^)]*?-?g?([0-9a-f]{7,})\)', out)
        if m:
            return m.group(1)
    except FileNotFoundError:
        pass
    return None


def parse_nextpnr_log(log_path):
    """Parse nextpnr --log output for utilization and timing."""
    text = Path(log_path).read_text()

    # Utilization: "Info: \t         SLICE_LUTX:    56/65200     0%"
    util = {}
    util_pat = re.compile(r'Info:\s+(\w+):\s+(\d+)/\s*(\d+)')
    for m in util_pat.finditer(text):
        name, used, avail = m.group(1), int(m.group(2)), int(m.group(3))
        util[name] = {"used": used, "available": avail}

    utilization = {
        "luts": util.get("SLICE_LUTX"),
        "ffs":  util.get("SLICE_FFX"),
        "bram": util.get("RAMB36E1"),
        "dsp":  util.get("DSP48E1"),
    }
    # Drop keys we couldn't find at all
    utilization = {k: v for k, v in utilization.items() if v is not None}

    # Timing: "Max frequency for clock 'NAME': F MHz (PASS/FAIL at T MHz)"
    timing = {}
    timing_pat = re.compile(
        r"Max frequency for clock\s+'([^']+)':\s+([\d.]+)\s+MHz\s+\((?:PASS|FAIL)\s+at\s+([\d.]+)\s+MHz\)"
    )
    for m in timing_pat.finditer(text):
        clk, fmax, target = m.group(1), float(m.group(2)), float(m.group(3))
        timing[clk] = {"fmax_mhz": fmax, "target_mhz": target}

    return utilization, timing


def lut_units_from_routed(routed_json):
    """lut_cells / lut_halves / lut_sites (+ memory split) of a nextpnr routed
    netlist, or None when it is absent."""
    import sys
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "collect"))
    import lut_units
    return lut_units.from_routed_path(routed_json)


def parse_yosys_log(log_path):
    """Extract yosys version from log header."""
    try:
        text = Path(log_path).read_text()
        for line in text.splitlines():
            line = line.strip()
            if line.startswith("Yosys"):
                # "Yosys 0.56 (git sha1 abc1234, ...)"
                m = re.match(r'Yosys\s+(\S+)', line)
                if m:
                    return m.group(1)
    except FileNotFoundError:
        pass
    return None


def read_runtime(runtime_path):
    """Read float seconds from runtime.txt, or None if missing."""
    try:
        return float(Path(runtime_path).read_text().strip())
    except (FileNotFoundError, ValueError):
        return None


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def build_stats(toolchain, example, part, top, build_dir,
                nextpnr_binary=None, docker_image=None, release_manifest=None):
    build_dir = Path(build_dir)

    utilization, timing = parse_nextpnr_log(build_dir / "nextpnr.log")
    nextpnr_version = get_nextpnr_version(nextpnr_binary, docker_image)
    yosys_version = parse_yosys_log(build_dir / "yosys.log")
    runtime = read_runtime(build_dir / "runtime.txt")

    bit_file = build_dir / f"{top}.bit"
    bitstream_sha256 = sha256_file(bit_file) if bit_file.exists() else None
    # the log's SLICE_LUTX numerator is cells and its denominator half-sites; the
    # routed netlist gives the unit-explicit set (tools/collect/lut_units.py)
    lut_units = lut_units_from_routed(build_dir / f"{top}_routed.json")
    if lut_units:
        utilization["lut_units"] = lut_units

    stats = {
        "toolchain": toolchain,
        "example": example,
        "timestamp": datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "versions": {
            "yosys": yosys_version,
            "nextpnr": nextpnr_version,
        },
        "bitstream_sha256": bitstream_sha256,
        "utilization": utilization,
        "timing": timing,
        "runtime_s": runtime,
    }
    if release_manifest:
        manifest = Path(release_manifest)
        if manifest.is_file():
            stats["provenance"] = {
                "release_manifest_sha256": sha256_file(manifest),
                "release": json.loads(manifest.read_text()),
            }

    out = build_dir / "stats.json"
    out.write_text(json.dumps(stats, indent=2) + "\n")
    print(f"wrote {out}")
