// config: indent_width=4
class cfg;
int a;
`uvm_object_utils_begin(cfg)
`uvm_field_int(a, UVM_DEFAULT)
// comment
`uvm_field_int(b, UVM_DEFAULT)
`uvm_object_utils_end
int c;
endclass
// expected -----
class cfg;
    int a;
    `uvm_object_utils_begin(cfg)
        `uvm_field_int(a, UVM_DEFAULT)
        // comment
        `uvm_field_int(b, UVM_DEFAULT)
    `uvm_object_utils_end
    int c;
endclass
