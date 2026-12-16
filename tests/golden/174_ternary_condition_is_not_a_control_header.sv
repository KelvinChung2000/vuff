module m;
assign x = t'(a ? b : c);
initial begin
if(a && !(b ? c : d)) x = f((a && b) ? c : d);
else if(b) x = 0;
end
endmodule
// expected -----
module m;
  assign x = t'(a ? b : c);
  initial begin
    if (a && !(b ? c : d)) x = f((a && b) ? c : d);
    else if (b) x = 0;
  end
endmodule
