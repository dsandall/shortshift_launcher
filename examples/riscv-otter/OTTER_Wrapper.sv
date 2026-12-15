`timescale 1ns / 1ps
//////////////////////////////////////////////////////////////////////////////////
// Company:
// Engineer: J. Callenes
//           P. Hummel
//
// Create Date: 01/20/2019 10:36:50 AM
// Design Name:
// Module Name: OTTER_Wrapper
// Project Name:
// Target Devices:
// Tool Versions:
// Description:
//
// Dependencies:
//
// Revision:
// Revision 0.01 - File Created
// Revision 0.10 - (Keefe Johnson, 1/14/2020) Removed keyboard and VGA for
//                 simplicity. Removed UART to free up serial lines for the
//                 programmer. Added debouncer to reset button. Added serial
//                 programmer and performance counter (MCU clock cycles). Minor
//                 style changes.
// Revision 0.20 - Added MCU UART TX output for automated test reporting.
//                 Programmer TX and MCU TX share the TX line via AND gate
//                 (both idle HIGH, mutually exclusive by protocol).
//////////////////////////////////////////////////////////////////////////////////

module OTTER_Wrapper_Programmable (
    input CLK,
    input BTNL,
    input BTNC,
    input [15:0] SWITCHES,
    input RX,
    input EXT_RST,            // External reset from Arduino (JC pin 7, active HIGH)
    output TX,
    output [15:0] LEDS,
    output [7:0] CATHODES,
    output [3:0] ANODES
);

  // INPUT PORT IDS ////////////////////////////////////////////////////////////
  localparam SWITCHES_AD    = 32'h11000000;
  localparam CLKCNTLO_AD    = 32'h11400000;
  localparam CLKCNTHI_AD    = 32'h11400004;

  // OUTPUT PORT IDS ///////////////////////////////////////////////////////////
  localparam LEDS_AD        = 32'h11080000;
  localparam SSEG_AD        = 32'h110C0000;
  localparam UART_TX_DATA_AD = 32'h11200000;
  localparam UART_TX_BUSY_AD = 32'h11200004;

  // Signals for connecting OTTER_MCU to OTTER_wrapper /////////////////////////
  logic s_interrupt, s_reset;
  logic sclk = '0;

  // Registers for IOBUS ///////////////////////////////////////////////////////
  logic [15:0] r_SSEG = '0;
  logic [15:0] r_LEDS = '0;
  logic [63:0] r_CLKCNT = '0;

  // Signals for IOBUS /////////////////////////////////////////////////////////
  logic [31:0] IOBUS_out, IOBUS_in, IOBUS_addr;
  logic IOBUS_wr;

  // Programmer TX wire ////////////////////////////////////////////////////////
  wire w_prog_tx;

  // Declare OTTER_CPU /////////////////////////////////////////////////////////
  OTTER_MCU MCU (
      .EXT_RESET(s_reset | EXT_RST),
      .INTR(s_interrupt),
      .CLK(sclk),
      .IOBUS_OUT(IOBUS_out),
      .IOBUS_IN(IOBUS_in),
      .IOBUS_ADDR(IOBUS_addr),
      .IOBUS_WR(IOBUS_wr),
      .PROG_RX(RX),
      .PROG_TX(w_prog_tx)
  );

  // Declare Seven Segment Display /////////////////////////////////////////////
  SevSegDisp SSG_DISP (
      .DATA_IN(r_SSEG),
      .CLK(CLK),
      .MODE(1'b0),
      .CATHODES(CATHODES),
      .ANODES(ANODES)
  );

  // Connect LEDS register to port /////////////////////////////////////////////
  assign LEDS = r_LEDS;

  // Debounce/one-shot the reset and interrupt buttons /////////////////////////
  debounce_one_shot DB_I (
      .CLK(sclk),
      .BTN(BTNL),
      .DB_BTN(s_interrupt)
  );
  debounce_one_shot DB_R (
      .CLK(sclk),
      .BTN(BTNC),
      .DB_BTN(s_reset)
  );

  // Clock divider to create 50 MHz clock for MCU //////////////////////////////
  always_ff @(posedge CLK) begin
    sclk <= ~sclk;
  end

  // Performance counter (MCU clock cycles) ////////////////////////////////////
  always_ff @(posedge sclk) begin
    r_CLKCNT = r_CLKCNT + 1;
  end

  // MCU UART TX — for test result output //////////////////////////////////////
  wire mcu_uart_tx_dv = IOBUS_wr && (IOBUS_addr == UART_TX_DATA_AD);
  wire w_mcu_tx_active;
  wire w_mcu_tx_serial;

  // 50 MHz MCU clock / 115200 baud = 434 clocks per bit
  uart_tx #(
      .CLKS_PER_BIT(434)
  ) mcu_uart_tx (
      .i_Clock(sclk),
      .i_Tx_DV(mcu_uart_tx_dv),
      .i_Tx_Byte(IOBUS_out[7:0]),
      .o_Tx_Active(w_mcu_tx_active),
      .o_Tx_Serial(w_mcu_tx_serial),
      .o_Tx_Done()
  );

  // TX output: AND programmer TX and MCU TX (both idle HIGH) //////////////////
  assign TX = w_prog_tx & w_mcu_tx_serial;

  // Connect board peripherals (Memory Mapped IO devices) to IOBUS /////////////
  // Inputs
  always_comb begin
    IOBUS_in = 32'b0;
    case (IOBUS_addr)
      SWITCHES_AD:     IOBUS_in[15:0] = SWITCHES;
      CLKCNTLO_AD:     IOBUS_in = r_CLKCNT[31:0];
      CLKCNTHI_AD:     IOBUS_in = r_CLKCNT[63:32];
      UART_TX_BUSY_AD: IOBUS_in[0] = w_mcu_tx_active;
    endcase
  end
  // Outputs
  always_ff @(posedge sclk) begin
    if (IOBUS_wr) begin
      case (IOBUS_addr)
        LEDS_AD: r_LEDS <= IOBUS_out[15:0];
        SSEG_AD: r_SSEG <= IOBUS_out[15:0];
      endcase
    end
  end

endmodule
