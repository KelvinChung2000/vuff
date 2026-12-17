// config: indent_width=4
module m;
assign a=25'h?; assign b=c?d:e; assign x=y&z|w^~v; assign q=!  a&&~b||-c; assign r=&  a;
logic[3:0]a; logic [3:0] [1:0]b;
localparam P=A?1:2;
assign y=a[i*8+:8]+a[7 : 0]+a[P?1:0];
foo#(.A(1))u_foo(.a(b));
always@(posedge clk)if(a)begin:lbl x<=1;end:lbl
initial begin repeat (3)@(posedge clk); ->ev; ->>ev2; x+=1; x=int'(y); x='{a:1,default : '0}; x={2{a}}; x={<<8{a}}; end
typedef enum logic[1:0]{ A,B }e_t; typedef struct packed{logic a;logic b;}s_t;
function automatic int f (int x);return x;endfunction
specify (a=>b)=(1:2:3); (a *> b)=1; endspecify
bufif0(strong1,weak0)#(1,2)g(a,b,c); and#1 g2(a,b);
endmodule
// expected -----
module m;
    assign a = 25'h?;
    assign b = c ? d : e;
    assign x = y & z | w ^~ v;
    assign q = !a && ~b || -c;
    assign r = &a;
    logic [3:0] a;
    logic [3:0][1:0] b;
    localparam P = A ? 1 : 2;
    assign y = a[i * 8 +: 8] + a[7:0] + a[P ? 1 : 0];
    foo #(.A(1)) u_foo (.a(b));
    always @(posedge clk) if (a) begin : lbl
        x <= 1;
    end : lbl
    initial begin
        repeat (3) @(posedge clk);
        -> ev;
        ->> ev2;
        x += 1;
        x = int'(y);
        x = '{a: 1, default: '0};
        x = {2{a}};
        x = {<<8{a}};
    end
    typedef enum logic [1:0] {A, B} e_t;
    typedef struct packed { logic a; logic b; } s_t;
    function automatic int f(int x);
        return x;
    endfunction
    specify
        (a => b) = (1:2:3);
        (a *> b) = 1;
    endspecify
    bufif0(strong1, weak0) #(1, 2) g(a, b, c);
    and #1 g2(a, b);
endmodule
