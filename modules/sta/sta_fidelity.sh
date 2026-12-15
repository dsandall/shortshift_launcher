#!/usr/bin/env bash
# sta-fidelity: does the reconstructed checkpoint the STA oracle times encode nextpnr's
# OWN placement and routing? No hardware needed.
#
# Both bitstreams go to canonical FASM through the SAME prjxray bit2fasm + bitread + db
# (all in the STA image), so FASM-dialect noise cancels and any remaining difference is
# a real configured-bit divergence:
#
#   nextpnr:  <fasm>.bit (the flow's own bitstream)          ─┐
#   recon:    <dcp> --(host Vivado write_bitstream)--> recon.bit ├─ bit2fasm --canonical, sorted diff
#                                                              ─┘
# sta_fidelity_verdict.py classifies each differing line (logic/signal routing, clock
# spine, benign) and folds the netlist repairs write_bitstream_from_dcp.tcl made
# (repairs.json) into NAMED, COUNTED exclusions. PASS only if zero logic/routing diffs
# remain outside them.
#
# Usage: STA_IMAGE=<shortshift-sta image> sta_fidelity.sh --fasm F --bit B --dcp D --out DIR [--label L]
#   F  nextpnr's FASM (for the WEMUX ground truth), B  nextpnr's bitstream built from it,
#   D  the reconstructed checkpoint (<prefix>_inter.dcp, or the oracle package's
#   bind_inter.dcp), DIR  scratch + outputs; DIR/sta_fidelity.json is the verdict.
# Host Vivado from VIVADO_BIN (default `vivado`). STA_FIDELITY_MEM caps the bit2fasm
# container (default 8g). STA_ORACLE_DATA (an oracle-data package, as for run_sta.sh)
# names a part other than the xc7a50t.
# Exit: 0 PASS, 10 FAIL (verdict written either way), anything else = the gate could not run.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
FASM= BIT= DCP= OUT= LABEL=
while [ $# -gt 0 ]; do
  case "$1" in
    --fasm) FASM="$2"; shift 2 ;;
    --bit) BIT="$2"; shift 2 ;;
    --dcp) DCP="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --label) LABEL="$2"; shift 2 ;;
    *) echo "sta_fidelity.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
for v in FASM BIT DCP OUT; do
  [ -n "${!v}" ] || { echo "sta_fidelity.sh: --${v,,} is required" >&2; exit 2; }
done
for f in "$FASM" "$BIT" "$DCP"; do
  [ -f "$f" ] || { echo "sta_fidelity.sh: missing $f" >&2; exit 2; }
done
STA_IMAGE="${STA_IMAGE:?set STA_IMAGE to the shortshift-sta image (shortshift addon install sta)}"
VIV="${VIVADO_BIN:-vivado}"
MEM="${STA_FIDELITY_MEM:-8g}"
PART=xc7a50tcpg236-1
FAMILY=artix7
if [ -n "${STA_ORACLE_DATA:-}" ]; then
  read -r PART FAMILY < <(python3 -I -c '
import json, sys
i = json.load(open(sys.argv[1]))
print(i["part"], i["family"])' "$STA_ORACLE_DATA/identity.json") \
    || { echo "sta_fidelity.sh: bad oracle data $STA_ORACLE_DATA" >&2; exit 2; }
fi
DB=/opt/sta/prjxray-db/$FAMILY
OD_ARGS=()
[ -n "${STA_ORACLE_DATA:-}" ] && OD_ARGS=(--oracle-data "$STA_ORACLE_DATA/identity.json")
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
LABEL="${LABEL:-$(basename "$FASM" .fasm)}"
rm -f "$OUT/sta_fidelity.json"

echo ">>> [$LABEL] 1/4 Vivado write_bitstream from the reconstructed checkpoint"
# WEMUX repair ground truth: SLICEM tiles that hold LUTRAM but carry NO WEMUX.CE feature
# use the WE site pin (WEMUX=WE is the zero-bit default). Vivado's site router
# re-derives WEMUX:CE at open when the CE pin is free, so the TCL needs the list.
WE_TILES="$(comm -23 \
  <(grep -oE '^[A-Za-z0-9_]+\.SLICEM_X0\.[ABCD]LUT\.RAM$' "$FASM" | cut -d. -f1 | sort -u) \
  <(grep -oE '^[A-Za-z0-9_]+\.SLICEM_X0\.WEMUX\.CE$' "$FASM" | cut -d. -f1 | sort -u) \
  | tr '\n' ' ')"
echo "    WEMUX=WE tiles (from the FASM): ${WE_TILES:-none}"
# Vivado runs in OUT so its journal and log stay out of the tree.
( cd "$OUT" && "$VIV" -mode batch -notrace -source "$HERE/write_bitstream_from_dcp.tcl" \
    -tclargs "$DCP" "$OUT/recon.bit" "$OUT/repairs.json" "$WE_TILES" \
    > "$OUT/write_bitstream.log" 2>&1 ) \
  || { echo "write_bitstream FAILED (see $OUT/write_bitstream.log)" >&2
       grep -E 'ERROR' "$OUT/write_bitstream.log" | head >&2; exit 3; }

echo ">>> [$LABEL] 2/4 bit2fasm --canonical on both bitstreams (STA image, one tool + db)"
cp "$BIT" "$OUT/nextpnr.bit"
docker run --rm -m "$MEM" --user "$(id -u):$(id -g)" -v "$OUT":/work/f \
  --entrypoint sh "$STA_IMAGE" -c "
    set -e
    for s in nextpnr recon; do
      /opt/sta/bin/bit2fasm --db-root $DB --part $PART --canonical /work/f/\$s.bit \
        > /work/f/\${s}_canon.fasm 2> /work/f/b2f_\$s.log
    done
    cat /opt/sta/identity.json > /work/f/sta_identity.json" \
  || { echo "bit2fasm FAILED (see $OUT/b2f_*.log)" >&2; tail -5 "$OUT"/b2f_*.log >&2; exit 4; }
docker image inspect -f '{{.Id}}' "$STA_IMAGE" > "$OUT/sta_image_id"

echo ">>> [$LABEL] 3/4 sorted diff"
LC_ALL=C sort -u "$OUT/nextpnr_canon.fasm" > "$OUT/np.sorted"
LC_ALL=C sort -u "$OUT/recon_canon.fasm" > "$OUT/rc.sorted"
LC_ALL=C comm -23 "$OUT/np.sorted" "$OUT/rc.sorted" > "$OUT/missing.txt"  # nextpnr set, recon dropped
LC_ALL=C comm -13 "$OUT/np.sorted" "$OUT/rc.sorted" > "$OUT/extra.txt"    # recon added, nextpnr lacks
LC_ALL=C comm -12 "$OUT/np.sorted" "$OUT/rc.sorted" > "$OUT/common.txt"

echo ">>> [$LABEL] 4/4 verdict + exclusion accounting"
python3 "$HERE/sta_fidelity_verdict.py" --label "$LABEL" \
  --fasm "$FASM" --bit "$BIT" --dcp "$DCP" --fidelity-dir "$OUT" \
  --identity "$OUT/sta_identity.json" --image-id "$(cat "$OUT/sta_image_id")" \
  --vivado-log "$OUT/write_bitstream.log" --part "$PART" "${OD_ARGS[@]}"
