# vivado.mk — shipped IN the toolchain package: self-contained; include from an example
# (raw-make dev path) or drive via `make -f` (the shortshift launcher's arbitration).
# ──────────────────────────────────────────────
# Target: vivado
# ──────────────────────────────────────────────

# Self-containment preamble: when invoked standalone via `make -f` by the shortshift
# launcher, supply the defaults. If another package already set SHORTSHIFT_HUB_LOADED,
# this block is inert (the ?= defaults are idempotent; the mkdir rule would otherwise be
# duplicated).
SHORTSHIFT_ROOT ?= $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/../..)
PART ?= xc7a50tcpg236-1
BUILD ?= $(CURDIR)/build
EXAMPLE ?= $(notdir $(CURDIR))
YOSYS_EXTRA_FLAGS ?=
EXTRA_DEPS ?=
SHORTSHIFT_PYTHON_BIN ?= python3
# Package commons (first included package supplies them; later packages skip — the
# SHORTSHIFT_HUB_LOADED guard): build-dir rule, clean, mega-tester path.
ifneq ($(SHORTSHIFT_HUB_LOADED),1)
SHORTSHIFT_HUB_LOADED := 1
$(BUILD)/%:
	mkdir -p $@
export PYTHONPATH := $(SHORTSHIFT_ROOT)/tools/mega-tester:$(PYTHONPATH)
.PHONY: clean
clean:
	rm -rf $(BUILD)
endif

VIVADO_TCL := $(SHORTSHIFT_ROOT)/modules/vivado/vivado.tcl

-include $(SHORTSHIFT_ROOT)/modules/vivado/config.mk

.PHONY: vivado
vivado: $(EXTRA_DEPS) | $(BUILD)/vivado
ifdef VIVADO_BIN
	@date +%s > $(BUILD)/vivado/.start_time
	cd $(BUILD)/vivado && \
	  export TOP=$(TOP) PART=$(PART) VLOG="$(abspath $(DESIGN_SOURCES))" XDC="$(abspath $(XDC))" && \
	  $(VIVADO_BIN) -mode batch -source $(VIVADO_TCL)
	@python3 -c "import time; print(round(time.time()-float(open('$(BUILD)/vivado/.start_time').read()),1))" \
	    > $(BUILD)/vivado/runtime.txt
else
	$(error VIVADO_BIN not set — copy modules/vivado/config.mk.example to config.mk)
endif

.PHONY: stats-vivado
stats-vivado: $(BUILD)/vivado/stats.json

$(BUILD)/vivado/stats.json: $(BUILD)/vivado/$(TOP).bit
	$(SHORTSHIFT_PYTHON_BIN) $(SHORTSHIFT_ROOT)/scripts/toolchains/parse_vivado.py \
	    --build-dir $(BUILD)/vivado \
	    --example $(EXAMPLE) \
	    --part $(PART) \
	    --top $(TOP)
	@# Deliverables export (zone split) — same shape as mono/openxc7/split.
	@# No FASM in the Vivado flow; the timing/util reports are its citable artifacts.
	@# (post_route.dcp stays in build/ — DCPs are large and regenerable.)
	@D="out/default/vivado"; mkdir -p "$$D"; \
	 for f in $(TOP).bit timing.rpt util.rpt stats.json runtime.txt; do \
	   cp -f "$(BUILD)/vivado/$$f" "$$D/" 2>/dev/null || true; done; \
	 echo "[export] default/vivado -> $$D"

.PHONY: test-vivado
test-vivado: $(BUILD)/vivado/$(TOP).bit
	$(SHORTSHIFT_PYTHON_BIN) test.py --bitstream $<
