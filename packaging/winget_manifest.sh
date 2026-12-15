#!/bin/sh
# Fill the winget installer manifest from a published release.
#   packaging/winget_manifest.sh <version>      e.g. 0.2.0 (tag v0.2.0)
set -eu
V="${1:?usage: winget_manifest.sh <version>}"
REPO="${SHORTSHIFT_RELEASE_REPO:-dsandall/shortshift_launcher}"
URL="https://github.com/$REPO/releases/download/v$V/shortshift-windows-x86_64.exe"
SHA="$(curl -fsSL "$URL.sha256" | awk '{print toupper($1)}')"
SRC="$(dirname "$0")/../packaging/winget/dsandall.shortshift"
LAST="$(ls "$SRC" | sort -V | tail -1)"
DST="$SRC/$V"
[ "$LAST" = "$V" ] || cp -r "$SRC/$LAST" "$DST"
for f in "$DST"/*.yaml; do sed -i "s/^PackageVersion: .*/PackageVersion: $V/" "$f"; done
sed -i "s#^    InstallerUrl: .*#    InstallerUrl: $URL#; s/^    InstallerSha256: .*/    InstallerSha256: $SHA/" "$DST/dsandall.shortshift.installer.yaml"
echo "manifest ready: $DST (submit to microsoft/winget-pkgs under manifests/d/dsandall/shortshift/$V)"
