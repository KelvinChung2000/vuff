// config: indent_width=4
interface bus_if (input logic clk);
logic [7:0] data;
modport mst (output data);
clocking cb @(posedge clk);
input data;
endclocking
property p_hold;
@(posedge clk) a |-> b;
endproperty
endinterface
class item extends base #(int);
rand bit [3:0] x;
constraint c_x {
x > 1;
if (y) {
x < 4;
} else {
x inside {[0:3]};
}
foreach (z[i])
z[i] == 1;
}
covergroup cg @(posedge clk);
cp_x: coverpoint x {
bins low = {1};
}
cross cp_x, cp_y;
endgroup
function new(string name = "item");
super.new(name);
x = 0;
endfunction
virtual task run();
fork
drive();
join_none
@(posedge clk);
endtask
extern function void show();
endclass
program stim (input logic clk);
initial begin
run();
end
endprogram
checker chk (logic a, clk);
sequence s_ab;
a ##1 b;
endsequence
assert property (@(posedge clk) a);
endchecker
module cell_m (input a, output y);
specify
(a => y) = 1;
endspecify
endmodule
// expected -----
interface bus_if (input logic clk);
    logic [7:0] data;
    modport mst (output data);
    clocking cb @(posedge clk);
        input data;
    endclocking
    property p_hold;
        @(posedge clk) a |-> b;
    endproperty
endinterface
class item extends base #(int);
    rand bit [3:0] x;
    constraint c_x {
        x > 1;
        if (y) {
            x < 4;
        } else {
            x inside {[0:3]};
        }
        foreach (z[i])
            z[i] == 1;
    }
    covergroup cg @(posedge clk);
        cp_x: coverpoint x {
            bins low = {1};
        }
        cross cp_x, cp_y;
    endgroup
    function new(string name = "item");
        super.new(name);
        x = 0;
    endfunction
    virtual task run();
        fork
            drive();
        join_none
        @(posedge clk);
    endtask
    extern function void show();
endclass
program stim (input logic clk);
    initial begin
        run();
    end
endprogram
checker chk (logic a, clk);
    sequence s_ab;
        a ##1 b;
    endsequence
    assert property (@(posedge clk) a);
endchecker
module cell_m (input a, output y);
    specify
        (a => y) = 1;
    endspecify
endmodule
