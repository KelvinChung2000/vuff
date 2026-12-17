// config: indent_width=4
module m;logic a;logic b; /* why */ logic c; // trailing
/* lead */ logic d;always_comb begin a=1;b=2;if(a)b=3;else b=4;end
always_ff @(posedge clk) begin end
generate if(X) begin:g logic q;end else if(Y) assign z=1; else begin end endgenerate
initial case(a)1:b=1;2:begin b=2;end default:;endcase
initial fork a=1;b=2;join
function int f(int x);int y;y=x;return y;endfunction
property p;int v;(a,v=1)|->##1 b;endproperty
endmodule module n;endmodule
class c;int a;int b;function new();super.new();a=1;endfunction endclass
package p;int a;(* keep *) int b;endpackage
// expected -----
module m;
    logic a;
    logic b; /* why */
    logic c; // trailing
    /* lead */ logic d;
    always_comb begin
        a = 1;
        b = 2;
        if (a) b = 3;
        else b = 4;
    end
    always_ff @(posedge clk) begin end
    generate
        if (X) begin : g
            logic q;
        end else if (Y) assign z = 1;
        else begin end
    endgenerate
    initial case (a)
        1: b = 1;
        2: begin
            b = 2;
        end
        default: ;
    endcase
    initial fork
        a = 1;
        b = 2;
    join
    function int f(int x);
        int y;
        y = x;
        return y;
    endfunction
    property p;
        int v;
        (a, v = 1) |-> ##1 b;
    endproperty
endmodule
module n; endmodule
class c;
    int a;
    int b;
    function new();
        super.new();
        a = 1;
    endfunction
endclass
package p;
    int a;
    (* keep *) int b;
endpackage
