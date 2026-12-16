`define Y
module m (
input logic a,
`ifdef Y
input logic [7:0] b,
`else
input logic c,
`endif
input d
);
sub u (
.a(a),
`ifdef Y
.b(b),
`else
.c(c),
`endif
.d(d)
);
endmodule
// expected -----
`define Y
module m (
  input logic       a,
  `ifdef Y
    input logic [7:0] b,
  `else
    input logic c,
  `endif
  input             d
);
  sub u (
    .a(a),
    `ifdef Y
      .b(b),
    `else
      .c(c),
    `endif
    .d(d)
  );
endmodule
