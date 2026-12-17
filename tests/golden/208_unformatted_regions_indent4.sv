// config: indent_width=4
module m;
logic   a;
// vuff: off
logic      b ;   logic c;
    assign   x={a,
  b};
// vuff: on
logic   d;
initial begin
x=1;
   // verilog_format: off  // a reason
 y   = 2; z=3;
    // verilog_format: on
x=1;
end
// vuff: off
endmodule
  module   n ; endmodule
// expected -----
module m;
    logic a;
    // vuff: off
logic      b ;   logic c;
    assign   x={a,
  b};
// vuff: on
    logic d;
    initial begin
        x = 1;
        // verilog_format: off  // a reason
 y   = 2; z=3;
    // verilog_format: on
        x = 1;
    end
    // vuff: off
endmodule
  module   n ; endmodule
