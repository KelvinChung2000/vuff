// config: indent_width=4
module m;
a1:assert property(@(posedge clk)a|->##1 b);
a2 : assert property(a##[1:3]b[*1:3]|=>b[->2] ##0 c);
a3:cover property(b [=2] ##[*] c[*] ##1 d[+]);
initial assert(a) else $error("x");
endmodule
class c#(int T=1)extends b#(T); rand int x;
constraint k{x dist{1:=2,[3:4]:/4}; if(x){x>1;}else{x inside{1,[2:3]};} (a)->b; }
function void g (int a); x=c#(1)::get(); y=q.sum()with(item); z=q.and(); endfunction
covergroup cg@(posedge c); cp:coverpoint x{bins a={1,2};bins b[]={[0:3]};} cr:cross cp,x; endgroup
endclass
// expected -----
module m;
    a1: assert property (@(posedge clk) a |-> ##1 b);
    a2: assert property (a ##[1:3] b [*1:3] |=> b [->2] ##0 c);
    a3: cover property (b [=2] ##[*] c [*] ##1 d [+]);
    initial assert (a) else $error("x");
endmodule
class c #(int T = 1) extends b #(T);
    rand int x;
    constraint k { x dist {1 := 2, [3:4] :/ 4}; if (x) { x > 1; } else { x inside {1, [2:3]}; } (a) -> b; }
    function void g(int a);
        x = c#(1)::get();
        y = q.sum() with (item);
        z = q.and();
    endfunction
    covergroup cg @(posedge c);
        cp: coverpoint x { bins a = {1, 2}; bins b[] = {[0:3]}; }
        cr: cross cp, x;
    endgroup
endclass
