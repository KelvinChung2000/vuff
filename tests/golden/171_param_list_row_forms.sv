`define W 8
module m #(A = `W, parameter B = 2,
C = 3, parameter X =
1 + 2,
localparam type s = struct packed {
logic a;
}) (input a);
endmodule
// expected -----
`define W 8
module m #(
  A = `W,
  parameter B = 2,
  C = 3,
  parameter X =
    1 + 2,
  localparam type s = struct packed {
    logic a;
  }
) (input a);
endmodule
