// tb_hazard3 — functional smoke test for the Hazard3 MCU example.
//
// Drives the board wrapper exactly as the mega-tester does (assert EXT_RST,
// release, idle RX high) and reconstructs the UART byte stream the firmware
// emits by tapping the IOBUS write strobe to UART_TX_DATA inside the wrapper.
// This runs the *actual* firmware (firmware/test_main.mem) through the real
// Hazard3 core + AHB bus + BRAM + IOBUS bridge, so it validates the integration
// end-to-end (modulo real silicon timing — HIL on the Basys3 is still the gate).
//
// Pass criterion: same as test.py — every "P<NN>" with no "F<NN>", then "DONE".
//
// Lives in sim/ so the example Makefile's `$(wildcard *.sv)` does not synthesise it.
`timescale 1ns / 1ps

module tb_hazard3;
  logic CLK = 0;
  logic EXT_RST = 1;
  logic RX = 1;        // UART idle high; no programming in this test
  logic [15:0] SWITCHES = 0;
  logic BTNL = 0, BTNC = 0;
  wire  TX;
  wire [15:0] LEDS;
  wire [7:0]  CATHODES;
  wire [3:0]  ANODES;

  HAZARD3_Wrapper_Programmable dut (
      .CLK(CLK), .BTNL(BTNL), .BTNC(BTNC), .SWITCHES(SWITCHES),
      .RX(RX), .EXT_RST(EXT_RST), .TX(TX),
      .LEDS(LEDS), .CATHODES(CATHODES), .ANODES(ANODES)
  );

  // 100 MHz board clock
  always #5 CLK = ~CLK;

  // UART_TX_DATA address (matches the wrapper localparam)
  localparam [31:0] UART_TX_DATA_AD = 32'h11200000;

  // Reconstruct the emitted byte stream from the IOBUS write strobe.
  integer ch_count = 0;
  byte    line [0:63];
  integer line_len = 0;
  integer fails = 0, passes = 0;
  logic   saw_done = 0;

  task automatic handle_line();
    string s = "";
    int i;
    for (i = 0; i < line_len; i++) s = {s, string'(line[i])};
    if (line_len >= 1 && line[0] == "P") begin
      passes++;
      $display("[tb] %s -> PASS", s);
    end else if (line_len >= 1 && line[0] == "F") begin
      fails++;
      $display("[tb] %s -> FAIL", s);
    end else if (s == "DONE") begin
      saw_done = 1;
      $display("[tb] DONE");
    end else if (line_len > 0) begin
      $display("[tb] (other) %s", s);
    end
  endtask

  always @(posedge dut.sclk) begin
    if (dut.IOBUS_wr && dut.IOBUS_addr == UART_TX_DATA_AD) begin
      byte c = byte'(dut.IOBUS_out[7:0]);
      ch_count++;
      if (c == "\n") begin
        handle_line();
        line_len = 0;
      end else if (line_len < 64) begin
        line[line_len] = c;
        line_len++;
      end
    end
  end

  initial begin
    int c;
    // Hold reset a while, then release (mirrors reader.assert/release_reset)
    EXT_RST = 1;
    repeat (200) @(posedge CLK);
    EXT_RST = 0;

    // Watchdog: the firmware has a ~10 ms startup delay then ~30 UART lines.
    // 12 M board cycles @100 MHz = 120 ms of sim, comfortably enough.
    for (c = 0; c < 12_000_000 && !saw_done; c++) @(posedge CLK);

    if (!saw_done)
      $display("[tb] RESULT: TIMEOUT (passes=%0d fails=%0d bytes=%0d)",
               passes, fails, ch_count);
    else if (fails == 0 && passes > 0)
      $display("[tb] RESULT: PASS (%0d tests, 0 failures)", passes);
    else
      $display("[tb] RESULT: FAIL (%0d passes, %0d failures)", passes, fails);
    $finish;
  end
endmodule
