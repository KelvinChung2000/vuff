module m;
assign a = f('{1, 2},
3
);
assign t = '{a: 1,
b: '{
2, 3}};
assign u = '{1, 2};
endmodule
// expected -----
module m;
  assign a = f(
    '{1, 2},
    3
  );
  assign t = '{
    a: 1,
    b: '{
      2, 3
    }
  };
  assign u = '{1, 2};
endmodule
