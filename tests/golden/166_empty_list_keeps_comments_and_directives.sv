module m;
sub u0 (
// no ports
);
sub u1 (
`ifdef SIM
.a(a)
`endif
);
endmodule
// expected -----
module m;
  sub u0 (
    // no ports
  );
  sub u1 (
    `ifdef SIM
      .a(a)
    `endif
  );
endmodule
