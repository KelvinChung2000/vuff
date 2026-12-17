// config: indent_width=4
module m;
  logic [3:0]      a;     // first
  logic            bcd;   // second
  my_type_t        efgh;
  logic [WIDTH-1:0] x;   // third
  assign a      = 1;
  assign abc    = x ? 1 :
                  y ? 2 : 3;
  assign abcdef = 2;
  foo u (
    .a       (b),
    .abc(c),
    // note
    .abcdef  (d)
  );
  bar v (
    .a  (b),

    .abc(c)
  );
  always_comb case (a)
    A:     x = 1;
    BBBB:  x = 2;
    default: x = 3;
  endcase
endmodule
// expected -----
module m;
    logic [3:0]         a;   // first
    logic               bcd; // second
    my_type_t           efgh;
    logic [WIDTH - 1:0] x;   // third
    assign a      = 1;
    assign abc    = x ? 1 :
                    y ? 2 : 3;
    assign abcdef = 2;
    foo u (
        .a      (b),
        .abc    (c),
        // note
        .abcdef (d)
    );
    bar v (
        .a (b),

        .abc(c)
    );
    always_comb case (a)
        A:       x = 1;
        BBBB:    x = 2;
        default: x = 3;
    endcase
endmodule
