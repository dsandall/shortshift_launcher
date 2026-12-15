# Debian/Ubuntu (and the toolchain images): riscv64-unknown-elf-; Arch: riscv64-elf-
PREFIX  ?= riscv64-unknown-elf-
CC       = $(PREFIX)gcc
OBJCOPY  = $(PREFIX)objcopy
OBJDUMP  = $(PREFIX)objdump

CFLAGS   = -march=rv32i -mabi=ilp32 -nostdlib -nostartfiles -T otter.ld
TARGET   = test_main

all: $(TARGET).mem

$(TARGET).elf: $(TARGET).S otter.ld
	$(CC) $(CFLAGS) -o $@ $<

$(TARGET).bin: $(TARGET).elf
	$(OBJCOPY) -O binary $< $@

# Convert binary to Verilog hex format (one 32-bit word per line, little-endian)
$(TARGET).mem: $(TARGET).bin bin2mem.py
	python3 bin2mem.py $< $@

disasm: $(TARGET).elf
	$(OBJDUMP) -d -M no-aliases $<

clean:
	rm -f $(TARGET).elf $(TARGET).bin $(TARGET).mem

.PHONY: all clean disasm
