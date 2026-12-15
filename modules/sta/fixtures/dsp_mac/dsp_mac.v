// DSP probe for the sta-fidelity gate: two registered 16x16 multiply-accumulates
// (DSP48E1 with A/B/M/P registers) fed by LFSRs, reduced onto the LEDs.
module dsp_mac (
    input  wire       clk,
    input  wire [7:0] sw,
    output wire [7:0] led
);
    reg [15:0] lfa = 16'hACE1, lfb = 16'h1D2B;
    always @(posedge clk) begin
        lfa <= {lfa[14:0], lfa[15] ^ lfa[13] ^ lfa[12] ^ lfa[10]} ^ {8'd0, sw};
        lfb <= {lfb[14:0], lfb[15] ^ lfb[14] ^ lfb[12] ^ lfb[3]};
    end
    reg [15:0] a1, b1, a2, b2;
    reg [31:0] m1, m2;
    reg [39:0] acc1 = 0, acc2 = 0;
    always @(posedge clk) begin
        a1 <= lfa; b1 <= lfb; a2 <= lfa ^ lfb; b2 <= {lfb[7:0], lfa[15:8]};
        m1 <= a1 * b1; m2 <= a2 * b2;
        acc1 <= acc1 + m1;
        acc2 <= sw[7] ? 40'd0 : acc2 + m2;
    end
    assign led = acc1[39:32] ^ acc2[39:32] ^ acc1[7:0];
endmodule
