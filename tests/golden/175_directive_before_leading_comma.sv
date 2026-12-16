`define X
module m (
  input a
`ifdef X
  , input b
`else
  , input c
`endif
);
endmodule
module n (
  input a
`ifdef NOPE
  , input b
`endif
  , input logic [3:0] d
);
endmodule
// expected -----
`define X
module m (
  input a
  `ifdef X
    , input b
  `else
    , input c
  `endif
);
endmodule
module n (
  input a
  `ifdef NOPE
    , input b
  `endif
  , input logic [3:0] d
);
endmodule
