# Your first project from scratch

After [the 4-bit adder example](example-rca.md), make a switch control an LED. Create and save each file below in the editor; no template files are needed.

## 1. Make a folder

From the `rca` folder, create a sibling folder. `codium .` opens it in VSCodium, the code editor.

```console
~/ss-examples/rca $ mkdir ../switch-led
~/ss-examples/rca $ cd ../switch-led
~/ss-examples/switch-led $ codium .
```

This is the same shortshift terminal as in the example (on Windows, the shortshift app from Start). Run the remaining commands in your new folder.

## 2. Write the design: `switch_led.sv`

This SystemVerilog module connects switch 0 to LED 0. The one-bit vectors keep the port names consistent with the board constraints.

<!-- file: switch-led/switch_led.sv -->
```systemverilog
module switch_led(input wire [0:0] sw, output wire [0:0] led);
    assign led = sw;
endmodule
```

## 3. Connect the board: `basys3.xdc`

The constraints map the module's ports to physical FPGA pins and select 3.3 V logic. For other switches, LEDs or buttons, use [Digilent's full Basys3 pin list](https://github.com/Digilent/digilent-xdc/blob/master/Basys-3-Master.xdc).

<!-- file: switch-led/basys3.xdc -->
```tcl
set_property PACKAGE_PIN V17 [get_ports {sw[0]}]
set_property IOSTANDARD LVCMOS33 [get_ports {sw[0]}]
set_property PACKAGE_PIN U16 [get_ports {led[0]}]
set_property IOSTANDARD LVCMOS33 [get_ports {led[0]}]
```

## 4. Describe the project: `shortshift.toml`

The `#:schema` line lets the editor check this file. `[design]` names the top module, its source files and its constraints.

<!-- file: switch-led/shortshift.toml -->
```toml
#:schema https://shortshift.doubularity.dev/schema.json
[design]
top = "switch_led"
sources = ["switch_led.sv"]
xdc = "basys3.xdc"
```

Build, then connect and power on the Basys3 before flashing:

```console
~/ss-examples/switch-led $ shortshift build
~/ss-examples/switch-led $ shortshift flash
```

The default flow writes `build/openxc7/switch_led.bit`; flashing loads the bitstream onto the board. Flip switch 0 to control LED 0.

## 5. Test without the board: `tb_switch_led.sv`

The testbench tries both switch values and checks the LED. `$dumpfile` records the signals in a waveform file; the testbench is not built into the FPGA.

<!-- file: switch-led/tb_switch_led.sv -->
```systemverilog
`timescale 1ns/1ps
module tb_switch_led;
    reg [0:0] sw;
    wire [0:0] led;
    switch_led dut(.sw(sw), .led(led));
    initial begin
        $dumpfile("build/switch_led.vcd");
        $dumpvars(0, tb_switch_led);
        sw = 0; #10;
        if (led !== 0) $fatal(1, "LED should be off");
        sw = 1; #10;
        if (led !== 1) $fatal(1, "LED should be on");
        $finish;
    end
endmodule
```

Append this block to `shortshift.toml`; the design sources are included automatically:

<!-- file: switch-led/shortshift.toml (append) -->
```toml
[sim]
top = "tb_switch_led"
sources = ["tb_switch_led.sv"]
```

```console
~/ss-examples/switch-led $ shortshift sim
```

The waveform is `build/switch_led.vcd`. Open it with Surfer if you installed it, or in the editor with Vaporview.

## 6. Recognize generated folders

shortshift creates `build/` (outputs, safe to delete) and `.vault/` ([build history](reference.md#commands)). If history can't be recorded, it warns; the build still counts.

## 7. Save with Git

Git tracks your source changes; `git init` creates its `.git/` history folder. If Git is missing on Ubuntu/Debian, run `sudo apt install git` (Windows: inside `wsl -d shortshift`).

```console
~/ss-examples/switch-led $ git init
```

Create `.gitignore` to exclude reproducible outputs and local build history:

<!-- file: switch-led/.gitignore -->
```gitignore
build/
.vault/
```

Make your first commit:

```console
~/ss-examples/switch-led $ git add switch_led.sv basys3.xdc shortshift.toml tb_switch_led.sv .gitignore
~/ss-examples/switch-led $ git commit -m "Add switch-to-LED project"
```

If Git requests your identity, follow its `git config` instructions and retry. Create an empty repository on GitHub (no README or license), then replace `YOUR-USER` below; GitHub may ask you to authenticate.

```console
~/ss-examples/switch-led $ git branch -M main
~/ss-examples/switch-led $ git remote add origin https://github.com/YOUR-USER/switch-led.git
~/ss-examples/switch-led $ git push -u origin main
```
