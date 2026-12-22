use crate::static_assert;

pub fn disable() {
    crate::csr::SStatus::clear(1u64 << 1);
}

pub fn enable() {
    crate::csr::SStatus::set(1u64 << 1);
}

pub fn init() {
    disable();
    crate::csr::Sie::write(0);
    crate::csr::Stvec::write(trap_entry as *const () as u64);
}

pub fn set_enable(source: u16, enable: bool) {
    let mask = 1u64 << source;
    if enable {
        crate::csr::Sie::set(mask);
    } else {
        crate::csr::Sie::clear(mask);
    }
}

#[repr(C, align(16))]
pub struct Frame {
    pub x: [usize; 32],
    pub sstatus: usize,
    pub sepc: usize,
    pub scause: usize,
    pub stval: usize,
    pub kernel_sp: usize,
}

static_assert! {
    core::mem::size_of::<Frame>() == 304,
    core::mem::offset_of!(Frame,x) == 0,
    core::mem::offset_of!(Frame,sstatus) == 256,
    core::mem::offset_of!(Frame,sepc) == 264,
    core::mem::offset_of!(Frame,scause) == 272,
    core::mem::offset_of!(Frame,stval) == 280,
    core::mem::offset_of!(Frame,kernel_sp) == 288
}

core::arch::global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    fn trap_entry();
}
