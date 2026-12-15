#!/usr/bin/env bash
# Vivado-STA-oracle driver: report setup/hold slack from Vivado running STA on
# nextpnr's OWN placement + routing (100% fidelity, via the FPGA-interchange path).
#
#   bind.fasm -> [container fasm2bels] logical(.netlist)+physical(.phys) interchange
#             -> [container RapidWright PhysicalNetlistToDcp] -> .dcp
#             -> [host Vivado] open_checkpoint -> report_timing -> setup/hold
#
# Vivado only OPENS the already-placed-and-routed checkpoint (no place/route, no MUXF
# macro model, no congestion) so it scales to dense/muxf designs. See README.md.
#
# Usage: STA_IMAGE=<shortshift-sta image> run_sta.sh [--fidelity] <example> [period_ns]
# STA_IMAGE is the add-on image (Dockerfile.sta: jar, schemas, prjxray-db and the
# xc7a50t conn.db + RapidWright device baked in); host Vivado comes from VIVADO_BIN.
# STA_ORACLE_DATA, when set, is an unpacked oracle-data package for another part
# (Dockerfile.oracle-data: conn.db, the RapidWright device file, identity.json); its part,
# family and files replace the xc7a50t defaults. The project is the cwd when its name is
# <example> (anywhere on disk), else <repo>/examples/<example>.
# --fidelity then runs the sta-fidelity gate (sta_fidelity.sh) on the same checkpoint;
# it needs nextpnr's bitstream beside the FASM (<fasm stem>.bit). Its exit code is the
# gate's: 0 PASS, 10 FAIL.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
FIDELITY=0
if [ "${1:-}" = "--fidelity" ]; then FIDELITY=1; shift; fi
EX="${1:?usage: run_sta.sh [--fidelity] <example> [period_ns]}"
PERIOD="${2:-10.0}"
PART="xc7a50tcpg236-1"
FAMILY="artix7"
VIV="${VIVADO_BIN:-vivado}"
STA_IMAGE="${STA_IMAGE:?set STA_IMAGE to the shortshift-sta image (shortshift addon install sta)}"
if [ "$(basename "$PWD")" = "$EX" ]; then PROJ="$PWD"; else PROJ="$ROOT/examples/$EX"; fi
MOUNT=(-v "$PROJ":/work/p)
CPROJ="/work/p"
IMG_F2B="$STA_IMAGE"; IMG_RW="$STA_IMAGE"
CONNDB="/opt/sta/xc7a50t_conn.db"
RW_MOUNT=()
if [ -n "${STA_ORACLE_DATA:-}" ]; then
  OD="$(cd "$STA_ORACLE_DATA" && pwd)"
  read -r PART FAMILY RWDEV < <(python3 -I -c '
import json, sys
i = json.load(open(sys.argv[1]))
print(i["part"], i["family"], i["rapidwright_device"])' "$OD/identity.json") \
    || { echo "bad oracle data $OD (no identity.json)" >&2; exit 1; }
  MOUNT+=(-v "$OD":/opt/sta/part:ro)
  CONNDB="/opt/sta/part/conn.db"
  # RapidWright reads <family>/<die>_db.dat(.md5) under its HOME (/opt/sta/home)
  RWDIR="/opt/sta/home/.local/share/RapidWright/data/devices/$FAMILY"
  RW_MOUNT=(-v "$OD/$RWDEV":"$RWDIR/$(basename "$RWDEV")":ro
            -v "$OD/$RWDEV.md5":"$RWDIR/$(basename "$RWDEV").md5":ro)
fi
DBROOT="/opt/sta/prjxray-db/$FAMILY"
SCHEMA="/opt/sta/schema/interchange"
CAPNP="/opt/sta/schema/capnp"

# Defaults target the split bind; override to run the SAME oracle on a monolithic build:
#   STA_DIR=opensstore STA_FASM=otter_soc_top.fasm STA_TOP=otter_soc_top STA_PREFIX=mono \
#     run_sta.sh riscv-otter-soc
STA_DIR="${STA_DIR:-opensstore-bind}"
STA_FASM="${STA_FASM:-bind.fasm}"
STA_PREFIX="${STA_PREFIX:-bind}"

# ── Oracle resource caps ────────────────────────────────────────────────────
# Measured on a 24-thread build host 2026-08-17: with no -Xmx the RapidWright JVM inherits the ergonomic
# ceiling (MaxHeapSize 8.33 GB = 1/4 RAM) and ParallelGCThreads=18, inside a container
# that ignores any caller `taskset` (docker's daemon spawns it: Cpus_allowed_list 0-23).
# N oracle workers therefore reserve N x 8.3 GB and spray GC — bandwidth-saturating work
# that inflates any co-running build. These caps bound that.
#
# NONE OF THIS IS KEY MATERIAL: oracle_action_key covers {target, artifact_shas,
# rapidwright_jar_sha256, vivado_version, period_ns}, so changing a limit never re-keys
# or invalidates a memoized reading. A cap that is too low turns into a LOUD failed
# reading, never a silently different fmax — raise ORACLE_JVM_XMX if a large
# design OOMs.
ORACLE_JVM_XMX="${ORACLE_JVM_XMX:-4g}"
ORACLE_JVM_PROCS="${ORACLE_JVM_PROCS:-2}"   # sizes GC threads; correctness-neutral
ORACLE_CPUS="${ORACLE_CPUS:-}"              # unset = unpinned (previous behaviour)
CPUSET_ARGS=()
[ -n "$ORACLE_CPUS" ] && CPUSET_ARGS=(--cpuset-cpus "$ORACLE_CPUS")
OUT="build/$STA_DIR"
D="$PROJ/$OUT"
C="$CPROJ/$OUT"
[ -f "$D/$STA_FASM" ] || { echo "no $D/$STA_FASM — build it first" >&2; exit 1; }
if [ -n "${STA_TOP:-}" ]; then
  TOP="$STA_TOP"
else
  # bind_top.v is only a provenance stub; the example Makefile is the authoritative
  # public top for both native-import and compatibility paths.
  TOP="$(sed -nE 's/^TOP[[:space:]]*:?=[[:space:]]*([^[:space:]]+).*/\1/p' \
    "$PROJ/Makefile" 2>/dev/null | head -n1)"
fi
[ -n "$TOP" ] || { echo "cannot determine TOP for $EX" >&2; exit 1; }
echo ">>> $EX  dir=$STA_DIR top=$TOP part=$PART  period=${PERIOD}ns"

# 1) FASM -> FPGA-interchange logical + physical netlist (nextpnr's full P&R).
echo ">>> [1/3] fasm2bels -> interchange"
docker run --rm -e CAPNP_PATH="$CAPNP" "${CPUSET_ARGS[@]}" "${MOUNT[@]}" \
  "$IMG_F2B" \
  --db_root "$DBROOT" --part "$PART" --connection_database "$CONNDB" \
  --fasm_file "$C/$STA_FASM" --top "$TOP" --allow_orphan_sinks \
  --logical_netlist "$C/$STA_PREFIX.netlist" --physical_netlist "$C/$STA_PREFIX.phys" \
  --interchange_xdc "$C/$STA_PREFIX.inter.xdc" --interchange_capnp_schema_dir "$SCHEMA" \
  > "$D/fasm2bels.log" 2>&1 || { echo "fasm2bels FAILED (see $OUT/fasm2bels.log)"; tail -6 "$D/fasm2bels.log"; exit 2; }

# 2) interchange -> Vivado DCP (RapidWright). Empty .xdc = no extra constraints.
# The image's RapidWright is PINNED to 2022.2.1: 2021.1.2 drops state on DSP/BRAM-class
# designs, 2023.2.1 breaks LV/LH long-wire restore, and >=2024 silently drops ALL routing
# (report_route_status reads "0 routing errors" vacuously and STA runs on estimated
# delays). Every reading records the bridge version.
echo ">>> [2/3] RapidWright -> DCP"
RW_CP="/opt/sta/rapidwright.jar:/opt/sta/gson.jar"
docker run --rm --entrypoint java "${CPUSET_ARGS[@]}" "${MOUNT[@]}" "${RW_MOUNT[@]}" "$IMG_RW" \
  -Xmx"$ORACLE_JVM_XMX" -XX:ActiveProcessorCount="$ORACLE_JVM_PROCS" \
  -cp "$RW_CP" com.xilinx.rapidwright.interchange.PhysicalNetlistToDcp \
  "$C/$STA_PREFIX.netlist" "$C/$STA_PREFIX.phys" "$C/$STA_PREFIX.inter.xdc" "$C/${STA_PREFIX}_inter.dcp" \
  > "$D/rapidwright.log" 2>&1 || { echo "RapidWright FAILED (see $OUT/rapidwright.log)"; tail -6 "$D/rapidwright.log"; exit 3; }

# 3) Vivado STA on the routed checkpoint.
echo ">>> [3/3] Vivado STA"
( cd "$HERE" && "$VIV" -mode batch -notrace -source report_inter_dcp_sta.tcl -tclargs \
    "$D/${STA_PREFIX}_inter.dcp" "$PERIOD" "$D/${EX}" > "$D/vivado_sta.log" 2>&1 ) \
  || { echo "vivado FAILED (see $OUT/vivado_sta.log)"; grep -iE 'ERROR' "$D/vivado_sta.log" | head; exit 4; }

echo ">>> RESULT:"
grep -E "fully routed nets|nets with routing errors" "$D/vivado_sta.log" | head -2 || true
grep "INTER_DCP_STA_RESULT" "$D/vivado_sta.log" || true
cat "$D/${EX}_slack.json"; echo

if [ "$FIDELITY" = 1 ]; then
  echo ">>> sta-fidelity"
  exec "$HERE/sta_fidelity.sh" --fasm "$D/$STA_FASM" --bit "$D/${STA_FASM%.fasm}.bit" \
    --dcp "$D/${STA_PREFIX}_inter.dcp" --out "$D/sta_fidelity" --label "$EX"
fi
