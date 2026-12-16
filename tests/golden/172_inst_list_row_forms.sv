// config: indent_width=4
`define W 8
module m;
sub u (.a(`W), .b(a ? b : c) // before
, .c({a,
b}), .d(x) /* d */, .e);
sub v (a, , b +
c);
endmodule
// expected -----
`define W 8
module m;
    sub u (
        .a(`W),
        .b(a ? b : c) // before
        , .c(
            {
                a,
                b
            }
        ),
        .d(x) /* d */ ,
        .e
    );
    sub v (
        a,,
        b +
            c
    );
endmodule
