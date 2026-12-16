`define SUM(a, b) ((a) + (b))
module m;
assign x = `SUM(p, /* q */ r); // sum
assign y = `SUM(
p,
r
);
initial $display(`__FILE__,`__LINE__);
endmodule
// expected -----
`define SUM(a, b) ((a) + (b))
module m;
  assign x = `SUM(p, /* q */ r); // sum
  assign y = `SUM(
p,
r
);
  initial $display(`__FILE__, `__LINE__);
endmodule
