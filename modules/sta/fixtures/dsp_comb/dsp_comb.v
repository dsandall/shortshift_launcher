// DSP48E1 with every register bypassed (CLK GND-tied): flops on both sides, with a LUT
// in between so yosys cannot absorb them into the DSP's A/B/P registers.
module dsp_comb (
    input  wire       clk,
    input  wire [7:0] sw,
    output reg  [7:0] led
);
    reg [15:0] ra = 16'hACE1, rb = 16'h1D2B;
    always @(posedge clk) begin
        ra <= {ra[14:0], ra[15] ^ ra[13]} ^ {8'd0, sw};
        rb <= {rb[14:0], rb[15] ^ rb[3]};
    end
    wire [15:0] a = ra ^ {sw, sw};
    wire [15:0] b = rb ^ {sw[3:0], sw, sw[7:4]};
    wire [31:0] p = a * b;
    always @(posedge clk) led <= p[31:24] ^ p[15:8] ^ {8{sw[0]}};
endmodule
