module m;
  real a = 1e-9;
  real b = 1.5E+3-2e-3;
  initial #1.0e-1 a = -1e-9;
endmodule
// expected -----
module m;
  real a = 1e-9;
  real b = 1.5E+3 - 2e-3;
  initial #1.0e-1 a = -1e-9;
endmodule
