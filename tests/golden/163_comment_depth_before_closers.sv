module m;
initial begin
// only comment
end
always_comb begin
case (a)
1: b = 1;
// last arm
endcase
// end of block
end
assign y = f(
// argument
c
// last argument
);
// end of module
endmodule
// expected -----
module m;
  initial begin
    // only comment
  end
  always_comb begin
    case (a)
      1: b = 1;
      // last arm
    endcase
    // end of block
  end
  assign y = f(
    // argument
    c
    // last argument
  );
  // end of module
endmodule
