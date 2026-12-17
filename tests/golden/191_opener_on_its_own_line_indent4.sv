// config: indent_width=4
module m
#(parameter int W = 1
)
(input logic a
);
typedef struct packed
{
logic b;
} s_t;
fifo
#(.W(W)
)
u_fifo
(.a(a)
);
fifo #(
.W(W)
)
u_a (
.a(a)
),
u_b (
.a(b)
);
fifo
u_c (
.a(a)
);
fifo
#(.W(W))
u_d
(.a(a));
assign x = box
#(int)::get(a);
endmodule
// expected -----
module m
#(
    parameter int W = 1
)
(
    input logic a
);
    typedef struct packed
    {
        logic b;
    } s_t;
    fifo
    #(
        .W(W)
    )
    u_fifo
    (
        .a(a)
    );
    fifo #(
        .W(W)
    )
    u_a (
        .a(a)
    ),
    u_b (
        .a(b)
    );
    fifo
    u_c (
        .a(a)
    );
    fifo
    #(.W(W))
    u_d
    (.a(a));
    assign x = box
        #(int)::get(a);
endmodule
