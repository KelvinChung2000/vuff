module m (
input logic [WIDTH-1:0] a,
input logic [NX*NY-1:0][WIDTH-1:0] b,
output logic [7:0] c,
output logic [3:0][7:0] d,
output logic e
);
endmodule
// expected -----
module m (
  input  logic [WIDTH - 1:0]                a,
  input  logic [NX * NY - 1:0][WIDTH - 1:0] b,
  output logic [7:0]                        c,
  output logic [3:0][7:0]                   d,
  output logic                              e
);
endmodule
