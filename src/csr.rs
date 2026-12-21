use core::arch::asm;

#[inline(always)]
pub fn read<const CSR: u16>() -> usize {
    let mut ret: usize = 0;
    unsafe {
        asm! {
            "csrr {}, {}",
            out(reg) ret,
            const CSR,
            options(nomem,nostack,preserves_flags)
        }
    }
    ret
}

#[inline(always)]
pub fn read_and_clear_imm<const CSR: u16, const IMM: usize>() -> usize {
    let mut old_value = 0usize;
    unsafe {
        asm!(
            "csrrci {}, {}, {}",
            out(reg) old_value,
            const CSR,
            const IMM,
            options(nomem,nostack,preserves_flags)

        )
    }
    old_value
}

#[inline(always)]
pub fn write<const CSR: u16>(data: usize) {
    unsafe {
        asm!(
            "csrw {}, {}",
            const CSR,
            in(reg) data,
            options(nomem, nostack, preserves_flags)
        )
    }
}

#[inline(always)]
pub fn set<const CSR: u16>(mask: usize) {
    unsafe {
        asm! {
            "csrs {}, {}",
            const CSR,
            in(reg) mask,
            options(nomem, nostack, preserves_flags)
        }
    }
}

#[inline(always)]
pub fn clear<const CSR: u16>(mask: usize) {
    unsafe {
        asm! {
            "csrc {}, {}",
            const CSR,
            in(reg) mask,
            options(nomem, nostack, preserves_flags)
        }
    }
}

pub const SSTATUS: u16 = 0x100;
pub const SIE: u16 = 0x104;
pub const STVEC: u16 = 0x105;
pub const SCOUNTEREN: u16 = 0x106;
pub const SENVCFG: u16 = 0x10A;
pub const SSCRATCH: u16 = 0x140;
pub const SEPC: u16 = 0x141;
pub const SCAUSE: u16 = 0x142;
pub const STVAL: u16 = 0x143;
pub const SIP: u16 = 0x144;
pub const SATP: u16 = 0x180;
pub const SCONTEXT: u16 = 0x5A8;
