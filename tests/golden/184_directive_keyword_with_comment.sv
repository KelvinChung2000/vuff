module m;
`ifndef SYNTHESIS // simulation only
logic a;
`else // SYNTHESIS
logic b;


`endif // SYNTHESIS
endmodule
// expected -----
module m;
  `ifndef SYNTHESIS // simulation only
    logic a;
  `else // SYNTHESIS
    logic b;

  `endif // SYNTHESIS
endmodule
