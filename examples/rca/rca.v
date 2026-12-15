// 4-bit ripple-carry adder on the Basys3: A on switches 3..0, B on switches 7..4,
// the sum on LEDs 3..0 and the carry out on LED 4.

module full_adder (
    input  wire a,
    input  wire b,
    input  wire cin,
    output wire sum,
    output wire cout
);
    assign sum  = a ^ b ^ cin;
    assign cout = (a & b) | (cin & (a ^ b));
endmodule

module rca4 (
    input  wire [3:0] a,
    input  wire [3:0] b,
    input  wire       cin,
    output wire [3:0] sum,
    output wire       cout
);
    wire [4:0] c;
    assign c[0] = cin;
    genvar i;
    generate
        for (i = 0; i < 4; i = i + 1) begin : stage
            full_adder fa (.a(a[i]), .b(b[i]), .cin(c[i]), .sum(sum[i]), .cout(c[i + 1]));
        end
    endgenerate
    assign cout = c[4];
endmodule

module rca_top (
    input  wire [7:0] sw,
    output wire [4:0] led
);
    rca4 adder (.a(sw[3:0]), .b(sw[7:4]), .cin(1'b0), .sum(led[3:0]), .cout(led[4]));
endmodule
