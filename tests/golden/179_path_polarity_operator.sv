module m (input a, b, output y, z);
  specify
  (a -=> y) = 1.5;
  (b +=> z) = 1;
  (posedge b => (y -: a)) = 2;
  endspecify
endmodule
// expected -----
module m (input a, b, output y, z);
  specify
    (a -=> y) = 1.5;
    (b +=> z) = 1;
    (posedge b => (y -: a)) = 2;
  endspecify
endmodule
