`timescale 1ns / 1ps
// SevSegDisp: show DATA_IN on the Basys3 four-digit display, as hex (MODE=0) or as
// decimal via BCD (MODE=1). CathodeDriver does the digit multiplexing.
//
// Rewrite for shortshift (MIT). Replaces an unattributed SevSegDisp.sv (2018) from the
// Cal Poly OTTER lab files, with the same module name and ports. That original is not
// redistributed here; it ships with the OTTER course materials.
module SevSegDisp (
    input        CLK,
    input        MODE,
    input [15:0] DATA_IN,
    output [7:0] CATHODES,
    output [3:0] ANODES
);

  logic [15:0] digits_dec;

  BCD to_dec (
      .HEX      (DATA_IN),
      .THOUSANDS(digits_dec[15:12]),
      .HUNDREDS (digits_dec[11:8]),
      .TENS     (digits_dec[7:4]),
      .ONES     (digits_dec[3:0])
  );

  CathodeDriver drive (
      .CLK     (CLK),
      .HEX     (MODE ? digits_dec : DATA_IN),
      .CATHODES(CATHODES),
      .ANODES  (ANODES)
  );

endmodule
