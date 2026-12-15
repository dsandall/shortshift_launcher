# riscv-otter: a multicycle RISC-V CPU (RV32I) on the Basys3.
# shortshift builds the FPGA side from shortshift.toml; this Makefile adds the firmware
# the CPU boots (firmware/test_main.mem, loaded into BRAM at synthesis by $readmemh).
# The firmware compiles inside the toolchain image (shortshift run), so no host
# RISC-V compiler is needed.

FW := firmware/test_main.mem

build: $(FW)
	shortshift build
flash: build
	shortshift flash

$(FW): firmware/test_main.S firmware/otter.ld firmware/bin2mem.py
	shortshift run -- make -C firmware

clean:
	rm -rf build

.PHONY: build flash clean
