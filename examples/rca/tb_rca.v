// Tries all 256 switch settings and checks the LEDs against a + b.
`timescale 1ns / 1ps
module tb_rca;
    reg  [7:0] sw;
    wire [4:0] led;
    integer errors = 0;

    rca_top dut (.sw(sw), .led(led));

    initial begin
        $dumpfile("build/rca.vcd");
        $dumpvars(0, tb_rca);
        for (integer i = 0; i < 256; i = i + 1) begin
            sw = i[7:0];
            #10;
            if (led !== sw[3:0] + sw[7:4]) begin
                $display("FAIL: %0d + %0d gave %0d", sw[3:0], sw[7:4], led);
                errors = errors + 1;
            end
        end
        if (errors == 0) $display("PASS: all 256 sums correct");
        else $display("FAIL: %0d wrong sums", errors);
        $finish;
    end
endmodule
