// config: indent_width=4
module m
import a::*; import b::*;
#(parameter X = 1)(input a);
endmodule
// expected -----
module m
    import a::*;
    import b::*;
#(parameter X = 1) (input a);
endmodule
