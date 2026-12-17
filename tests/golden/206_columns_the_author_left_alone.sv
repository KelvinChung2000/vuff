module m;
  logic a;  // first
  logic [3:0] bcd;  // second
  assign a = 1;
  assign   abc = 2;
  foo u (
    .a(b),
    .abc(c)
  );
endmodule
// expected -----
module m;
  logic a; // first
  logic [3:0] bcd; // second
  assign a = 1;
  assign abc = 2;
  foo u (
    .a(b),
    .abc(c)
  );
endmodule
