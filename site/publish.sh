#!/bin/sh
# Build the site from this checkout and copy it to the web server, adding files only
# (old schema/<version>.json files stay published). The destination is not in the repo:
#   SITE_DEST=user@host:path/to/shortshift-site site/publish.sh
# SS_SITE_MAC=1 shows the macOS tab as released (default: "not available yet").
set -eu
: "${SITE_DEST:?set SITE_DEST=user@host:path (the folder the site is served from)}"
here=$(cd "$(dirname "$0")/.." && pwd)
out=$(mktemp -d)
chmod 755 "$out"   # rsync -a copies this mode to the served folder; mktemp makes it 0700
trap 'rm -rf "$out"' EXIT
SS_SITE_MAC="${SS_SITE_MAC:-0}" python3 "$here/site/build.py" "$out"
rsync -a "$out/" "$SITE_DEST/"
echo "published to $SITE_DEST"
