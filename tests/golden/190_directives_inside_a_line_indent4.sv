// config: indent_width=4
`define FAST
module m (
input a `ifdef FAST , input logic [3:0] b `endif , input c
);
assign x = a `ifdef FAST + b `else + c `endif ;
assign y = `ifdef SLOW b `else c `endif; // tail
`ifdef SLOW logic p; `else logic q; `endif
foo u (
.a(`ifdef FAST b `else c `endif), .b(d));
assign z = a `ifdef SLOW
+ b `else + c
`endif
;
endmodule
// expected -----
`define FAST
module m (
    input a `ifdef FAST , input logic [3:0] b `endif,
    input c
);
    assign x = a `ifdef FAST + b `else + c `endif;
    assign y = `ifdef SLOW b `else c `endif; // tail
    `ifdef SLOW logic p; `else logic q; `endif
    foo u (
        .a(`ifdef FAST b `else c `endif),
        .b(d)
    );
    assign z = a
    `ifdef SLOW
        + b
    `else
            + c
    `endif
    ;
endmodule
