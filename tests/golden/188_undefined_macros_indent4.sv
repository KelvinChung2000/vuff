// config: indent_width=4
`include "registers.svh"
module m `PORT_IMPORTS #(parameter int W = `WIDTH, parameter `INV_PARAM(id_p)) (
input logic [`WIDTH-1:0] a, input logic [`RANGE] b,
output `BUS_T(W) c
);
`FF(q, d, '0, clk_i, rst_ni)
`FFL(q2, d2, en, '0);
`RAM_CELL u_ram (
.clk(clk));
localparam int Base = 32'h`BASE_ADDR;
assign c = `CORE.valid ? `MASK : `SIGN_EXTEND(a, W);
always_comb begin
if (a)
`REPORT(a)
else `REPORT(b)
casez (a)
`OP_LOAD, `OP_STORE: x = 1;
default: `FATAL("bad")
endcase
end
endmodule
// expected -----
`include "registers.svh"
module m `PORT_IMPORTS #(parameter int W = `WIDTH, parameter `INV_PARAM(id_p)) (
    input  logic     [`WIDTH - 1:0] a,
    input  logic     [`RANGE]       b,
    output `BUS_T(W)                c
);
    `FF(q, d, '0, clk_i, rst_ni)
    `FFL(q2, d2, en, '0);
    `RAM_CELL u_ram (
        .clk(clk)
    );
    localparam int Base = 32'h`BASE_ADDR;
    assign c = `CORE.valid ? `MASK : `SIGN_EXTEND(a, W);
    always_comb begin
        if (a)
            `REPORT(a)
        else `REPORT(b)
        casez (a)
            `OP_LOAD, `OP_STORE: x = 1;
            default: `FATAL("bad")
        endcase
    end
endmodule
