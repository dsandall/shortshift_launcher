#!/usr/bin/env python3
"""Parse openxc7 build outputs into stats.json."""

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from parse_nextpnr import build_stats


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build-dir",    required=True)
    ap.add_argument("--example",      required=True)
    ap.add_argument("--part",         required=True)
    ap.add_argument("--top",          required=True)
    ap.add_argument("--docker-image", default=None,
                    help="Docker image containing nextpnr-xilinx for version detection")
    ap.add_argument("--nextpnr-binary", default=None)
    ap.add_argument("--release-manifest", default=None)
    args = ap.parse_args()

    build_stats("openxc7", args.example, args.part, args.top,
                args.build_dir, nextpnr_binary=args.nextpnr_binary,
                docker_image=args.docker_image,
                release_manifest=args.release_manifest)


if __name__ == "__main__":
    main()
