// config: indent_width=4
module m;
always_comb case (a)
A,
B: x = 1;
C: case (b)
1: y = 1;
2: begin
y = 2;
end
endcase
D: x = y +
z;
endcase
always_comb
case (a) inside
[1:2],
5: x = 1;
endcase
always_ff @(posedge clk) if (a) begin
x <= y;
end else case (q)
1: x <= 1;
endcase
initial foreach (x[i]) if (x[i])
y = 1;
case (P)
1,
2: assign z = 1;
endcase
for (genvar i = 0; i < 3; i++) if (i)
assign y = 1;
endmodule
// expected -----
module m;
    always_comb case (a)
        A,
        B: x = 1;
        C: case (b)
            1: y = 1;
            2: begin
                y = 2;
            end
        endcase
        D: x = y +
            z;
    endcase
    always_comb
        case (a) inside
            [1:2],
            5: x = 1;
        endcase
    always_ff @(posedge clk) if (a) begin
        x <= y;
    end else case (q)
        1: x <= 1;
    endcase
    initial foreach (x[i]) if (x[i])
        y = 1;
    case (P)
        1,
        2: assign z = 1;
    endcase
    for (genvar i = 0; i < 3; i++) if (i)
        assign y = 1;
endmodule
