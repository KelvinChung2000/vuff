module m;
  logic [N*2-1:0] a;
  initial begin
    a = b-c;
    a = -b-(-c);
    a = b*-1;
    a[i-1] = {W-1{1'b0}};
    a = c ? -1 : b- 1;
  end
endmodule
// expected -----
module m;
  logic [N * 2 - 1:0] a;
  initial begin
    a = b - c;
    a = -b - (-c);
    a = b * -1;
    a[i - 1] = {W - 1{1'b0}};
    a = c ? -1 : b - 1;
  end
endmodule
