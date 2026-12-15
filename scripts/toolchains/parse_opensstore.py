#!/usr/bin/env python3
"""Parse opensstore build outputs into stats.json."""

import argparse
import sys
from pathlib import Path

# Allow importing sibling module
sys.path.insert(0, str(Path(__file__).parent))
from parse_nextpnr import build_stats


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build-dir",       required=True)
    ap.add_argument("--example",         required=True)
    ap.add_argument("--part",            required=True)
    ap.add_argument("--top",             required=True)
    ap.add_argument("--nextpnr-binary",  default=None,
                    help="Path to nextpnr-xilinx binary for version detection")
    ap.add_argument("--release-manifest", default=None)
    args = ap.parse_args()

    build_stats("opensstore", args.example, args.part, args.top,
                args.build_dir, nextpnr_binary=args.nextpnr_binary,
                release_manifest=args.release_manifest)


if __name__ == "__main__":
    main()
