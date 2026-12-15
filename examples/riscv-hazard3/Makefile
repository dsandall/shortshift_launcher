# riscv-hazard3: the Hazard3 RV32I CPU in the Otter's board harness (same wrapper,
# memory map, serial programmer, firmware and test protocol as riscv-otter).
# The CPU and memory subsystem differ.
# shortshift builds the FPGA side from shortshift.toml; this Makefile adds the firmware
# the CPU boots (firmware/test_main.mem, loaded into BRAM at synthesis by $readmemh).
# The firmware compiles inside the toolchain image (shortshift run).

FW := firmware/test_main.mem

build: $(FW)
	shortshift build
sim: $(FW)
	shortshift sim
flash: build
	shortshift flash

$(FW): firmware/test_main.S firmware/otter.ld firmware/bin2mem.py
	shortshift run -- make -C firmware

clean:
	rm -rf build

.PHONY: build sim flash clean
