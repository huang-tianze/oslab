//! 我的问题吗？怎么rust的编译期的操作这么弱。rust的表达能力好弱
//! 也没有NTTP，也没有 constexpr static class::variable
//! 写个编译期可变的这么难
//! 以上
//! 更新：再见了NTTP，还是直接 const 好写，再见了编译期分发

use core::arch::asm;

use crate::{abi, csr, runtime::KernelCell};

// VP in [0x8602_3000,0x9000_0000), align(4096)
pub const PAGE_SIZE: usize = 4096;
pub const POOL_START: usize = 0x8602_3000;
pub const POOL_END: usize = 0x9000_0000;
pub const PAGE_COUNT: usize = (POOL_END - POOL_START) / PAGE_SIZE;

pub const DIRECT_MAP_OFFSET: usize = 0xffff_ffbf_8000_0000;

pub fn phys_to_kernel(pp: usize) -> usize {
    pp.wrapping_add(DIRECT_MAP_OFFSET)
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PageState {
    Free = 0,
    Caller = 1,
    AddressSpace = 2,
    PageTable = 3,
}

pub struct Pager {
    state: [u8; PAGE_COUNT],
    cursor: usize,
}

impl Pager {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self {
            state: [PageState::Free as u8; PAGE_COUNT],
            cursor: 0,
        }
    }

    fn take(&mut self, kind: PageState) -> Option<usize> {
        for step in 0..PAGE_COUNT {
            let index = (self.cursor + step) % PAGE_COUNT;
            if self.state[index] == PageState::Free as u8 {
                self.state[index] = kind as u8;
                self.cursor = (index + 1) % PAGE_COUNT;
                return Some(POOL_START + index * PAGE_SIZE);
            }
        }
        None
    }

    fn index_of(&self, pa: usize) -> Option<usize> {
        if !pa.is_multiple_of(PAGE_SIZE) {
            return None;
        }
        let offset = pa.checked_sub(POOL_START)?;
        let index = offset / PAGE_SIZE;
        (index < PAGE_COUNT).then_some(index)
    }

    fn release(&mut self, pa: usize, expect: PageState) -> Result<(), i32> {
        let index = self.index_of(pa).ok_or(-(abi::EINVAL as i32))?;
        if self.state[index] != expect as u8 {
            return Err(-(abi::EINVAL as i32));
        }
        self.state[index] = PageState::Free as u8;
        Ok(())
    }

    fn change(&mut self, pa: usize, from: PageState, to: PageState) -> bool {
        match self.index_of(pa) {
            Some(index) if self.state[index] == from as u8 => {
                self.state[index] = to as u8;
                true
            }
            _ => false,
        }
    }
}

static PAGER: KernelCell<Pager> = KernelCell::new(Pager::new());

pub fn alloc_page(kind: PageState) -> Option<usize> {
    PAGER.with(|pager| {
        let pa = pager.take(kind)?;
        unsafe { core::ptr::write_bytes(phys_to_kernel(pa) as *mut u8, 0, PAGE_SIZE) };
        Some(pa)
    })
}

pub fn free_page(pa: usize, expect: PageState) -> Result<(), i32> {
    PAGER.with(|pager| pager.release(pa, expect))
}

pub fn change_page_state(pa: usize, from: PageState, to: PageState) -> bool {
    PAGER.with(|pager| pager.change(pa, from, to))
}

pub fn install_direct_map() {
    let satp = csr::read::<{ csr::SATP }>();
    let root_phys = (satp & ((1usize << 44) - 1)) << 12;
    let root = phys_to_kernel(root_phys) as *mut u64;

    let start_va = phys_to_kernel(POOL_START) & !((1usize << 21) - 1);
    let end_va = phys_to_kernel(POOL_END);
    let mut va = start_va;

    unsafe {
        while va < end_va {
            let root_index = (va >> 30) & 0x1ff;
            let l1_index = (va >> 21) & 0x1ff;
            let root_entry = *root.add(root_index);
            if root_entry & 1 == 0 {
                panic!("pool direct map: kernel root entry missing");
            }
            let l1_phys = ((root_entry as usize >> 10) & ((1usize << 44) - 1)) << 12;
            let l1 = phys_to_kernel(l1_phys) as *mut u64;

            let pa = va.wrapping_sub(DIRECT_MAP_OFFSET);
            let leaf = ((pa >> 12) << 10) | 0xC7;
            let slot = l1.add(l1_index);
            if *slot & 1 == 0 {
                *slot = leaf as u64;
            }
            va += 1usize << 21;
        }
        asm!("sfence.vma", options(nostack));
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn oslab_page_alloc(physical: *mut u64) -> i32 {
    if physical.is_null() || !(physical as usize).is_multiple_of(8) {
        return -(abi::EINVAL as i32);
    }
    match alloc_page(PageState::Caller) {
        Some(pa) => {
            unsafe { physical.write(pa as u64) };
            0
        }
        None => -(abi::ENOMEM as i32),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_page_free(physical: u64) -> i32 {
    let pa = physical as usize;
    if !(POOL_START..POOL_END).contains(&pa) || !pa.is_multiple_of(PAGE_SIZE) {
        return -(abi::EINVAL as i32);
    }
    match free_page(pa, PageState::Caller) {
        Ok(()) => 0,
        Err(err) => err,
    }
}
