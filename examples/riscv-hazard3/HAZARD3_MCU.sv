`timescale 1ns / 1ps
//////////////////////////////////////////////////////////////////////////////////
// HAZARD3_MCU — drop-in replacement for OTTER_MCU built around the Hazard3 core.
//
// Presents the *same* port interface as examples/riscv-otter/OTTER_CPU.sv's
// OTTER_MCU so the surrounding board wrapper (peripherals, MMIO map, UART-TX
// test reporting, serial programmer) is identical to the Otter example. The
// only thing that differs between the two examples is the CPU + memory
// subsystem inside this module — i.e. this is the apples-to-apples comparison
// point.
//
// Subsystem:
//   - Hazard3 (Luke Wren, Apache-2.0) configured as plain RV32I (no A/C/M, so
//     no DSP inference — same class as the Otter, which builds with -nodsp).
//   - A single AHB5/AHB-Lite master from hazard3_cpu_1port, fanned out to:
//       * a word-wide BRAM (byte write enables) at 0x0000_0000, initialised
//         from firmware/test_main.mem via $readmemh (same scheme as the Otter), and
//       * an IOBUS bridge for the 0x1xxx_xxxx MMIO region, which converts AHB
//         data-phase reads/writes into the Otter IOBUS contract the wrapper
//         expects (combinational IOBUS_IN read, single-cycle IOBUS_WR pulse).
//   - The Otter serial `programmer` (reused verbatim) writes firmware into the
//     BRAM back-door while holding the CPU in reset.
//
// Bus timing note: with an always-ready slave (hready=1, hresp=OKAY) every AHB
// transfer is address-phase in cycle N, data-phase in cycle N+1. We register
// the address-phase controls into the data phase; the BRAM read is naturally
// registered (driven from the address-phase address) so read data lands in the
// data phase, matching the Otter memory's one-cycle IO read latency.
//////////////////////////////////////////////////////////////////////////////////

`default_nettype none

module HAZARD3_MCU #(
    // 2**MEM_WORDS_LOG2 32-bit words of BRAM. 14 -> 64 KiB, matching the Otter's
    // 16x BRAM36 footprint for a fair comparison.
    parameter MEM_WORDS_LOG2 = 14
) (
    input  wire        CLK,         // MCU clock (the wrapper's sclk, ~50 MHz)
    input  wire        INTR,        // external interrupt button -> irq[0]
    input  wire        EXT_RESET,   // active-HIGH reset
    input  wire [31:0] IOBUS_IN,    // MMIO read data (combinational from wrapper)
    output wire [31:0] IOBUS_OUT,   // MMIO write data
    output wire [31:0] IOBUS_ADDR,  // MMIO address
    output wire        IOBUS_WR,    // MMIO write strobe (one CLK pulse)
    input  wire        PROG_RX,     // serial programmer RX
    output wire        PROG_TX      // serial programmer TX
);

  localparam AW = MEM_WORDS_LOG2;

  // ---------------------------------------------------------------------------
  // Serial programmer (reused from the Otter example, verbatim module)
  // ---------------------------------------------------------------------------
  wire        prog_mcu_reset;
  wire [31:0] prog_ram_addr;   // byte address, word-aligned
  wire [31:0] prog_ram_data;
  wire        prog_ram_we;

  programmer #(
      .CLK_RATE     (50),
      .BAUD         (115200),
      .IB_TIMEOUT   (200),
      .WAIT_TIMEOUT (500)
  ) programmer (
      .clk       (CLK),
      .rst       (EXT_RESET),
      .srx       (PROG_RX),
      .stx       (PROG_TX),
      .mcu_reset (prog_mcu_reset),
      .ram_addr  (prog_ram_addr),
      .ram_data  (prog_ram_data),
      .ram_we    (prog_ram_we)
  );

  // ---------------------------------------------------------------------------
  // Reset: assert async, deassert synchronously. CPU held in reset while the
  // programmer is loading (or on external/button reset).
  // ---------------------------------------------------------------------------
  wire cpu_rst = EXT_RESET | prog_mcu_reset;
  reg [1:0] rst_sync = 2'b00;
  always @(posedge CLK or posedge cpu_rst) begin
    if (cpu_rst) rst_sync <= 2'b00;
    else         rst_sync <= {rst_sync[0], 1'b1};
  end
  wire rst_n = rst_sync[1];

  // ---------------------------------------------------------------------------
  // Hazard3 CPU — single AHB5 master
  // ---------------------------------------------------------------------------
  wire [31:0] haddr;
  wire        hwrite;
  wire [1:0]  htrans;
  wire [2:0]  hsize;
  wire [2:0]  hburst;     // ignored (flat, always-ready memory)
  wire [3:0]  hprot;      // ignored
  wire        hmastlock;  // ignored
  wire [7:0]  hmaster;    // ignored
  wire        hexcl;      // ignored (no A extension)
  wire [31:0] hwdata;
  reg  [31:0] hrdata;

  wire        pwrup_req;
  wire        unblock_out;

  hazard3_cpu_1port #(
      .RESET_VECTOR   (32'h0000_0000),  // firmware _start (otter.ld ORIGIN = 0)
      .MTVEC_INIT     (32'h0000_0000),
      .EXTENSION_A    (0),              // no atomics
      .EXTENSION_C    (0),              // no compressed -> matches rv32i firmware
      .EXTENSION_M    (0),              // no mul/div -> no DSP inference
      .CSR_M_MANDATORY(1),
      .CSR_M_TRAP     (1),
      .CSR_COUNTER    (0),
      .DEBUG_SUPPORT  (0),
      .NUM_IRQS       (1),
      .RESET_REGFILE  (0),
      .MUL_FAST       (0),
      .MULH_FAST      (0),
      .FAST_BRANCHCMP (1),
      .BRANCH_PREDICTOR(0)
  ) cpu (
      .clk                        (CLK),
      .clk_always_on              (CLK),
      .rst_n                      (rst_n),

      .pwrup_req                  (pwrup_req),
      .pwrup_ack                  (pwrup_req),    // tied back
      .clk_en                     (/* unused */),
      .unblock_out                (unblock_out),
      .unblock_in                 (unblock_out),  // tied back

      .haddr                      (haddr),
      .hwrite                     (hwrite),
      .htrans                     (htrans),
      .hsize                      (hsize),
      .hburst                     (hburst),
      .hprot                      (hprot),
      .hmastlock                  (hmastlock),
      .hmaster                    (hmaster),
      .hexcl                      (hexcl),
      .hready                     (1'b1),         // single-cycle slave
      .hresp                      (1'b0),         // always OKAY
      .hexokay                    (1'b1),
      .hwdata                     (hwdata),
      .hrdata                     (hrdata),

      .fence_i_vld                (/* unused */),
      .fence_d_vld                (/* unused */),
      .fence_rdy                  (1'b1),

      .dbg_req_halt               (1'b0),
      .dbg_req_halt_on_reset      (1'b0),
      .dbg_req_resume             (1'b0),
      .dbg_halted                 (/* unused */),
      .dbg_running                (/* unused */),
      .dbg_data0_rdata            (32'h0),
      .dbg_data0_wdata            (/* unused */),
      .dbg_data0_wen              (/* unused */),
      .dbg_instr_data             (32'h0),
      .dbg_instr_data_vld         (1'b0),
      .dbg_instr_data_rdy         (/* unused */),
      .dbg_instr_caught_exception (/* unused */),
      .dbg_instr_caught_ebreak    (/* unused */),
      .dbg_sbus_addr              (32'h0),
      .dbg_sbus_write             (1'b0),
      .dbg_sbus_size              (2'h0),
      .dbg_sbus_vld               (1'b0),
      .dbg_sbus_rdy               (/* unused */),
      .dbg_sbus_err               (/* unused */),
      .dbg_sbus_wdata             (32'h0),
      .dbg_sbus_rdata             (/* unused */),

      .mhartid_val                (32'h0),
      .eco_version                (4'h0),

      .irq                        (INTR),         // masked unless firmware sets mie
      .soft_irq                   (1'b0),
      .timer_irq                  (1'b0)
  );

  // ---------------------------------------------------------------------------
  // Address-phase -> data-phase registers
  //   sel_io: 0x1xxx_xxxx (haddr[28]) is the MMIO window; everything else BRAM.
  // ---------------------------------------------------------------------------
  wire ahb_active = htrans[1];   // NONSEQ/SEQ (IDLE/BUSY have bit1 = 0)
  wire sel_io_ap  = haddr[28];

  reg        d_active = 1'b0;
  reg        d_write  = 1'b0;
  reg        d_sel_io = 1'b0;
  reg [31:0] d_addr   = 32'h0;
  reg [1:0]  d_size   = 2'b0;
  always @(posedge CLK) begin
    d_active <= ahb_active;
    d_write  <= hwrite;
    d_sel_io <= sel_io_ap;
    d_addr   <= haddr;
    d_size   <= hsize[1:0];
  end

  // ---------------------------------------------------------------------------
  // BRAM: 1-read / 1-write, word-wide, byte write enables.
  //
  // The read port uses the live address-phase address; the write port uses the
  // registered data-phase address (AHB delivers a write's address one cycle
  // before its data). When a load's address phase collides with the preceding
  // store's data phase on the same word, the read port reads stale data, so we
  // add a read-to-write byte-forwarding path over the registered read — the
  // same scheme as libfpga's sram_sync_1r1w R2W_FORWARDING (Luke Wren). Without
  // it, back-to-back store->load to one word returns garbage (SW/LW, SB/LB,
  // SH/LH all break; verified in sim/).
  // ---------------------------------------------------------------------------
  (* ram_style = "block" *)
  reg [31:0] mem [0:(1<<AW)-1];
  initial $readmemh("firmware/test_main.mem", mem);

  // CPU byte enables for the data phase (AHB places sub-word data on the byte
  // lane selected by the address, so we write hwdata lanes directly).
  wire        cpu_wr = d_active & d_write & ~d_sel_io;
  wire [3:0]  cpu_be = (d_size == 2'b00) ? (4'b0001 << d_addr[1:0]) :  // byte
                       (d_size == 2'b01) ? (4'b0011 << d_addr[1:0]) :  // half
                                            4'b1111;                    // word

  // Write port (programmer back-door wins over CPU; they never overlap because
  // the programmer holds the CPU in reset while loading).
  wire          wr_en   = prog_ram_we | cpu_wr;
  wire [AW-1:0] wr_word = prog_ram_we ? prog_ram_addr[AW+1:2] : d_addr[AW+1:2];
  wire [31:0]   wr_data = prog_ram_we ? prog_ram_data : hwdata;
  wire [3:0]    wr_be   = prog_ram_we ? 4'b1111 : cpu_be;
  wire [3:0]    wr_en_be = wr_en ? wr_be : 4'b0000;

  wire [AW-1:0] rd_word = haddr[AW+1:2];

  integer i;
  always @(posedge CLK)
    for (i = 0; i < 4; i = i + 1)
      if (wr_en_be[i]) mem[wr_word][i*8 +: 8] <= wr_data[i*8 +: 8];

  reg [31:0] sram_rdata;
  always @(posedge CLK)
    sram_rdata <= mem[rd_word];

  // Read-to-write forwarding: replay last cycle's read/write addresses so the
  // data-phase read data can override bytes written to the same word that cycle.
  reg [AW-1:0] rd_word_q, wr_word_q;
  reg [31:0]   wr_data_q;
  reg [3:0]    wr_en_be_q;
  always @(posedge CLK) begin
    rd_word_q  <= rd_word;
    wr_word_q  <= wr_word;
    wr_data_q  <= wr_data;
    wr_en_be_q <= wr_en_be;
  end

  reg [31:0] sram_fwd;
  always @(*)
    for (i = 0; i < 4; i = i + 1)
      sram_fwd[i*8 +: 8] = (rd_word_q == wr_word_q && wr_en_be_q[i]) ?
                           wr_data_q[i*8 +: 8] : sram_rdata[i*8 +: 8];

  // ---------------------------------------------------------------------------
  // IOBUS bridge + read-data mux
  // ---------------------------------------------------------------------------
  assign IOBUS_ADDR = d_addr;
  assign IOBUS_OUT  = hwdata;                       // data-phase write data
  assign IOBUS_WR   = d_active & d_write & d_sel_io;

  always @(*) hrdata = d_sel_io ? IOBUS_IN : sram_fwd;

endmodule

`default_nettype wire
