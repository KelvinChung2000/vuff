module RequestGenerator
#(
	parameter location= 0,
	parameter OUTPORTPORTS =4
)
(
  input reset,
  input gen_enable,
	input  [1:0] req_up_i,
	input  [1:0][OUTPORTPORTS-1:0] ack_dw_i,
	input  [1:0] PacketEnable_up_i,
  output [1:0] PacketEnableack_up_o,
	input  [1:0]Tailpassed_dw_i,
	output [1:0]req_dw_o,
	output logic[1:0] PacketEnable_dw_o
	);
  logic[1:0] PacketEnable;
endmodule
// expected -----
module RequestGenerator
#(
  parameter location = 0,
  parameter OUTPORTPORTS = 4
)
(
  input                                  reset,
  input                                  gen_enable,
  input        [1:0]                     req_up_i,
  input        [1:0][OUTPORTPORTS - 1:0] ack_dw_i,
  input        [1:0]                     PacketEnable_up_i,
  output       [1:0]                     PacketEnableack_up_o,
  input        [1:0]                     Tailpassed_dw_i,
  output       [1:0]                     req_dw_o,
  output logic [1:0]                     PacketEnable_dw_o
);
  logic [1:0] PacketEnable;
endmodule
