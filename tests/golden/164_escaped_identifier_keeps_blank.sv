module m;
logic \a+b ;
assign \a+b =\c[0] ;
assign y={\a+b ,\c[0] };
endmodule
// expected -----
module m;
  logic \a+b ;
  assign \a+b = \c[0] ;
  assign y = {\a+b , \c[0] };
endmodule
