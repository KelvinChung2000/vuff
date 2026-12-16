module m;
assign y = { // first
a,
b // last
};
endmodule
// expected -----
module m;
  assign y = { // first
    a,
    b // last
  };
endmodule
