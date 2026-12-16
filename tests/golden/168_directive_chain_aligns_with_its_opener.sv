module m;
always_comb begin
if (a)
`ifdef FAST
b = 1;
`else
b = 2;
`endif
end
`ifdef SIM
logic [7:0] t[] = '{
`else
const logic [7:0] t[] = '{
`endif
1,
2
};
endmodule
// expected -----
module m;
  always_comb begin
    if (a)
      `ifdef FAST
        b = 1;
      `else
        b = 2;
      `endif
  end
  `ifdef SIM
    logic [7:0] t[] = '{
  `else
    const logic [7:0] t[] = '{
  `endif
    1,
    2
  };
endmodule
