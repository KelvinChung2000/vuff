// config: indent_width=4
primitive q(o,a,c);output o;input a,c;reg o;initial o=0;table (01) 0:?:1;
// hold
0 ? : ? : - ; endtable
endprimitive
config cfg;design top; default liblist a b;endconfig
module m;
initial randcase 1:x=1;2:begin x=2;end endcase
initial randsequence(main) main:a b|c;a:{x=1;};endsequence
endmodule
// expected -----
primitive q(o, a, c);
    output o;
    input a, c;
    reg o;
    initial o = 0;
    table
        (01) 0 : ? : 1;
        // hold
        0 ? : ? : -;
    endtable
endprimitive
config cfg;
    design top;
    default liblist a b;
endconfig
module m;
    initial randcase
        1: x = 1;
        2: begin
            x = 2;
        end
    endcase
    initial randsequence(main)
        main: a b | c;
        a: { x = 1; };
    endsequence
endmodule
