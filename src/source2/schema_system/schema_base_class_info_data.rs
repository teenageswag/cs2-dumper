use memflow::prelude::v1::*;

#[repr(C)]
pub struct SchemaBaseClassInfoData {
    pub offset: u32,                       // 0x0000
    pad_0: [u8; 0x14],                     // 0x0004
    pub class: Pointer64<SchemaBaseClass>, // 0x0018
}

unsafe impl Pod for SchemaBaseClassInfoData {}

#[repr(C)]
pub struct SchemaBaseClass {
    pad_0: [u8; 0x10],                       // 0x0000
    pub name: Pointer64<ReprCString>,        // 0x0010
    pub binary_name: Pointer64<ReprCString>, // 0x0018
    pub module_name: Pointer64<ReprCString>, // 0x0020
}

unsafe impl Pod for SchemaBaseClass {}
