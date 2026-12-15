`timescale 1ns / 1ps
// BCD: 16-bit binary to four BCD digits (shift-and-add-3, "double dabble").
//
// Rewrite for shortshift (MIT). Replaces an unattributed BCD.sv (2018) from the Cal Poly
// OTTER lab files, with the same module name and ports. That original is not
// redistributed here; it ships with the OTTER course materials.
module BCD (
    input        [15:0] HEX,
    output logic [ 3:0] THOUSANDS,
    output logic [ 3:0] HUNDREDS,
    output logic [ 3:0] TENS,
    output logic [ 3:0] ONES
);

  // {digits[15:0], bin[15:0]}: shift the binary in from the bottom; before each shift,
  // add 3 to any digit that is 5 or more so it carries correctly after doubling.
  logic [31:0] sr;

  always_comb begin
    sr = {16'd0, HEX};
    for (int step = 0; step < 16; step++) begin
      for (int d = 0; d < 4; d++) begin
        if (sr[16+4*d+:4] >= 4'd5) sr[16+4*d+:4] = sr[16+4*d+:4] + 4'd3;
      end
      sr = sr << 1;
    end
    {THOUSANDS, HUNDREDS, TENS, ONES} = sr[31:16];
  end

endmodule
