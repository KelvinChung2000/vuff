`define W 8
module m(
(* mark = "x" *)
input wire [`W-1:0] awaddr,
(* keep *) output logic [3:0] q, input /* why */ clk,
axi_if.master m_axi, axi_if s_axi,
input logic b // before
, input logic c
);
endmodule
// expected -----
`define W 8
module m (
  (* mark = "x" *)
  input wire          [`W - 1:0] awaddr,
  (* keep *) output logic [3:0] q,
  input /* why */ clk,
        axi_if.master            m_axi,
        axi_if                   s_axi,
  input logic                    b // before
  , input logic c
);
endmodule
