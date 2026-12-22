#![allow(non_upper_case_globals)]

//! 思路来源 cpp namespace, type_trait, concept, template

/// 通用 CSR 寄存器描述符。
///
/// - `NUM`：12 位 CSR 地址（对应 C++ 模板参数 `R`）。
/// - `WRITABLE`：对应 C++ 的 `Traits<R>::writable`，决定是否生成写操作。
pub struct CsrReg<const NUM: u16, const WRITABLE: bool = true>;

macro_rules! GenCsrRegs {
    ($($name:ident,$id:expr $(, $premission:expr)?);* $(;)?) => {
        $(
            GenCsrRegs! {@emit $name, $id $(, $premission)?}
        )*
    };


    (@emit $($name:ident,$id:expr);*) => {
        $(pub type $name = CsrReg<$id>;)*
    };

    (@emit $($name:ident,$id:expr,$premission:expr);*) => {
        $(pub type $name = CsrReg<$id,$premission>;)*
    };
}

GenCsrRegs! {
    SStatus, 0x100;
    Sie, 0x104;
    Stvec, 0x105;
    Scounteren, 0x106;
    Senvcfg, 0x10A;
    Sscratch, 0x140;
    Sepc, 0x141;
    Scause, 0x142;
    Stval, 0x143;
    Sip, 0x144;
    Satp, 0x180;
    Scontext, 0x5A8;
}
