`include "defs.svh"
module m;
logic a;
`include "missing_body.svh"
logic b;
endmodule
// expected -----
`include "defs.svh"
module m;
  logic a;
  `include "missing_body.svh"
  logic b;
endmodule
