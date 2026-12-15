#!/usr/bin/env python3
"""Parse Vivado build outputs into stats.json."""

import argparse
import datetime
import hashlib
import json
import re
from pathlib import Path


def parse_util_rpt(rpt_path):
    """
    Parse Vivado utilization report.

    Vivado util.rpt has a section like:
      | Slice LUTs*           |  4660 |     0 |   20800 |  22.40 |
      | Slice Registers       |   638 |     0 |   41600 |   1.53 |
      | RAMB36/FIFO*          |    16 |     0 |      75 |  21.33 |
      | DSPs                  |     0 |     0 |     120 |   0.00 |
    """
    text = Path(rpt_path).read_text()

    def find_row(keyword):
        # Columns: | Name | Used | Fixed | Prohibited | Available | Util% |
        pat = re.compile(
            r'\|\s*' + re.escape(keyword) +
            r'[^|]*\|\s*(\d+)\s*\|\s*\d+\s*\|\s*\d+\s*\|\s*(\d+)\s*\|'
        )
        m = pat.search(text)
        if m:
            return {"used": int(m.group(1)), "available": int(m.group(2))}
        return None

    import sys
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "collect"))
    import lut_units
    return {
        "luts": find_row("Slice LUTs"),  # physical LUT6 SITES (Vivado's own unit)
        "ffs":  find_row("Slice Registers"),
        "bram": find_row("RAMB36/FIFO"),
        "dsp":  find_row("DSPs"),
        # cells / halves / sites from the Primitives table + Slice LUTs row
        "lut_units": lut_units.from_vivado_util_rpt(text),
    }


def parse_timing_rpt(rpt_path):
    """
    Derive Fmax from Vivado timing_summary report.

    Uses the Clock Summary table for period and the Intra Clock Table for WNS:
      Clock  Waveform(ns)    Period(ns)  Frequency(MHz)
      clk    {0.000 5.000}   10.000      100.000

      Clock  WNS(ns)  ...
      clk      7.181  ...

    Fmax = 1 / (period_ns - WNS_ns) * 1000
    """
    text = Path(rpt_path).read_text()
    timing = {}

    # Parse Clock Summary: fixed-width table after "Clock  Waveform" header
    periods = {}
    clk_sum_pat = re.compile(
        r'^(\S+)\s+\{[\d.\s]+\}\s+([\d.]+)\s+([\d.]+)',
        re.MULTILINE,
    )
    for m in clk_sum_pat.finditer(text):
        clk_name = m.group(1)
        if clk_name in ("Clock", "-----"):
            continue
        periods[clk_name] = float(m.group(2))  # Period(ns)

    # Parse Intra Clock Table for WNS: line after header row
    # "clk   7.181   0.000  ..."
    intra_pat = re.compile(
        r'^(\S+)\s+([\d.]+)\s+[\d.]+\s+\d+\s+\d+\s+([\d.]+)',
        re.MULTILINE,
    )
    for m in intra_pat.finditer(text):
        clk_name = m.group(1)
        if clk_name not in periods:
            continue
        wns_ns     = float(m.group(2))
        period_ns  = periods[clk_name]
        if period_ns <= wns_ns:
            continue
        fmax_mhz   = round(1000.0 / (period_ns - wns_ns), 2)
        target_mhz = round(1000.0 / period_ns, 2)
        timing[clk_name] = {"fmax_mhz": fmax_mhz, "target_mhz": target_mhz}

    return timing


def parse_vivado_version(log_path):
    try:
        text = Path(log_path).read_text()
        m = re.search(r'Vivado\s+v([\d.]+)', text)
        return m.group(1) if m else None
    except FileNotFoundError:
        return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build-dir", required=True)
    ap.add_argument("--example",   required=True)
    ap.add_argument("--part",      required=True)
    ap.add_argument("--top",       required=True)
    args = ap.parse_args()

    build_dir = Path(args.build_dir)

    utilization = parse_util_rpt(build_dir / "util.rpt")
    # Remove None entries
    utilization = {k: v for k, v in utilization.items() if v is not None}

    timing = parse_timing_rpt(build_dir / "timing.rpt")

    version = parse_vivado_version(build_dir / "vivado.log")

    try:
        runtime = float((build_dir / "runtime.txt").read_text().strip())
    except (FileNotFoundError, ValueError):
        runtime = None

    bit_file = build_dir / f"{args.top}.bit"
    bitstream_sha256 = hashlib.sha256(bit_file.read_bytes()).hexdigest() if bit_file.exists() else None

    stats = {
        "toolchain": "vivado",
        "example": args.example,
        "timestamp": datetime.datetime.utcnow().strftime("%Y-%m-%dT%H:%M:%SZ"),
        "versions": {"vivado": version},
        "bitstream_sha256": bitstream_sha256,
        "utilization": utilization,
        "timing": timing,
        "runtime_s": runtime,
    }

    out = build_dir / "stats.json"
    out.write_text(json.dumps(stats, indent=2) + "\n")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
