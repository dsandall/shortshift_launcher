# Example: a 4-bit adder on the Basys3

Simulate a ripple-carry adder, build its bitstream and load it onto a Basys3.
First, [set up shortshift](setup.md).

## 1. Open a shortshift terminal

shortshift runs on Linux, so every command below goes into a Linux terminal. Only the
way you open that terminal depends on your computer; after that, Windows and Linux are
the same.

| Your computer | Open the terminal |
|---|---|
| Windows | Press the Windows key, type `shortshift`, press Enter. Setup installed a small Linux system (WSL); this opens its terminal. |
| Linux | Open your usual terminal (Ctrl+Alt+T on Ubuntu). |

![Start search on Windows with the shortshift terminal selected](../assets/guide/win-start.png)

Go to the example:

```console
~ $ cd ~/ss-examples/rca
~/ss-examples/rca $
```

If `~/ss-examples` is missing, run `shortshift examples ~/ss-examples` first. From
PowerShell instead of the Start menu, `wsl -d shortshift` opens the same terminal.

| File | What it contains |
|---|---|
| `rca.v` | The adder and its switch and LED connections |
| `tb_rca.v` | A testbench that checks all 256 inputs |
| `basys3.xdc` | The board's switch and LED connections |
| `shortshift.toml` | The project settings |

To edit the example in VSCodium, run:

```console
~/ss-examples/rca $ codium .
```

Use `code .` instead if you chose Visual Studio Code.

## 2. Simulate

<!-- site:demo Simulate -->
```console
~/ss-examples/rca $ shortshift sim
[sim] compile        iverilog  tb_rca             1.7s
[sim] run            vvp       tb_rca
VCD info: dumpfile build/rca.vcd opened for output.
PASS: all 256 sums correct
tb_rca.v:23: $finish called at 2560000 (1ps)
[sim] done (log: build/sim.log, waveform: build/rca.vcd)
```
<!-- /site:demo -->

The `PASS` line means the adder is right for every input.

The waveform is `build/rca.vcd`. Click it in the editor's file list: Vaporview, the
editor's waveform viewer, opens it. With [Surfer](https://surfer-project.org) installed,
`surfer build/rca.vcd` opens it there instead.

## 3. Build the bitstream

<!-- site:demo Build -->
```console
~/ss-examples/rca $ shortshift build
…
[build] done: build/openxc7/rca_top.bit (log: build/openxc7/build.log)
```
<!-- /site:demo -->

It takes about ten seconds. The `done:` line names the bitstream file.

## 4. Program the board

Plug in the Basys3 by USB and switch it on, then:

<!-- site:demo Flash -->
```console
~/ss-examples/rca $ shortshift flash
…
Load SRAM: [==================================================] 100.00%
Done
[flash] done
```
<!-- /site:demo -->

On Windows, the first run asks for administrator approval for **usbipd-win**,
which shares the board's USB connection with Linux. Choose **Yes**.


## 5. Try the adder

Set A on switches 3–0 and B on switches 7–4. LEDs 3–0 show the sum; LED 4 shows
the carry.

![Basys3: B on switches 7-4, A on switches 3-0, the sum on LEDs 3-0 and the carry on LED 4](../assets/rca-basys3.svg)

## When something fails

`shortshift doctor` checks the setup and prints a fix for each problem.

Next: [create your own project, file by file](new-project.md).
