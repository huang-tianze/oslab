pub fn fence() {
    unsafe {
        core::arch::asm! {
            "fence iorw, iorw",
        }
    }
}

pub fn fence_i() {
    unsafe {
        core::arch::asm! {
            "fence.i",
        }
    }
}

pub fn sfence_vma() {
    unsafe {
        core::arch::asm! {
            "sfence.vma zero, zero",
        }
    }
}

pub fn sfence_vma_vaddr(vaddr: usize) {
    unsafe {
        core::arch::asm! {
            "sfence.vma {}, zero",
            in(reg) vaddr,
        }
    }
}

pub fn sfence_vma_asid(asid: u16) {
    unsafe {
        core::arch::asm! {
            "sfence.vma {}, zero",
            in(reg) asid,
        }
    }
}
