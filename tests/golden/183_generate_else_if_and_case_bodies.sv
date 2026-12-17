module m;
if (A) begin : g_a
assign x = 1;
end else if (B) begin : g_b
assign x = 2;
end else begin : g_c
assign x = 3;
end
if (A)
assign y = 1;
always_comb
case (s)
0:
x = 1;
default:
x = 2;
endcase
endmodule
// expected -----
module m;
  if (A) begin : g_a
    assign x = 1;
  end else if (B) begin : g_b
    assign x = 2;
  end else begin : g_c
    assign x = 3;
  end
  if (A)
    assign y = 1;
  always_comb
    case (s)
      0:
        x = 1;
      default:
        x = 2;
    endcase
endmodule
