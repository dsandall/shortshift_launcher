#!/usr/bin/env bash
# Build shortshift-sta (Dockerfile.sta) from pinned sources on shortshift-base.
# Usage: build_sta_image.sh [tag]   (BASE=<base image> overrides the base tag)
#
# Everything is fetched by commit/sha inside the build (fasm2bels, its schemas,
# python-fpga-interchange, f4pga-rr-graph, RapidWright 2022.2.1, gson 2.8.5); nothing is
# taken from the host. Expect ~2 min for the connection database on top of the pip builds.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
TAG="${1:-shortshift-sta:dev}"
BASE="${BASE:-ghcr.io/dsandall/shortshift-base:5}"
docker build --build-arg BASE="$BASE" -t "$TAG" -f "$HERE/Dockerfile.sta" "$HERE"
docker run --rm --entrypoint cat "$TAG" /opt/sta/identity.json; echo
echo "built $TAG"
