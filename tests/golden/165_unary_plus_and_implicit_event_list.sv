module m;
assign a = +1;
assign b = (+c)+ +d;
assign e = {+a,f(+b)};
always @(*) g = h*i;
always @( * ) g = h;
endmodule
// expected -----
module m;
  assign a = +1;
  assign b = (+c) + +d;
  assign e = {+a, f(+b)};
  always @(*) g = h * i;
  always @(*) g = h;
endmodule
