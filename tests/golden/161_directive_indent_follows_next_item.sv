module m;
`define WIDTH 8
logic a;
initial begin
a = 1;
`undef WIDTH
end
assign y = b +
`define LATE 1
c;
`define LAST
endmodule
// expected -----
module m;
  `define WIDTH 8
  logic a;
  initial begin
    a = 1;
    `undef WIDTH
  end
  assign y = b +
  `define LATE 1
    c;
  `define LAST
endmodule
