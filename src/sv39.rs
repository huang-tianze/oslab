use core::arch::asm;
use core::ffi::c_void;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::lab_api::OslabMapping;
use crate::pager::{self, PAGE_SIZE, PageState};
use crate::{abi, csr, platform, runtime::KernelCell};

pub const PTE_V: usize = 1 << 0;
pub const PTE_R: usize = 1 << 1;
pub const PTE_W: usize = 1 << 2;
pub const PTE_X: usize = 1 << 3;
pub const PTE_U: usize = 1 << 4;
pub const PTE_A: usize = 1 << 6;
pub const PTE_D: usize = 1 << 7;

pub const MEM_READ: u64 = 1;
pub const MEM_WRITE: u64 = 2;
pub const MEM_EXEC: u64 = 4;
pub const MEM_USER: u64 = 8;

pub const USER_START: usize = 0x10000;
pub const USER_END: usize = 0x3fffff0000;

const MAX_SPACES: usize = 64;

static BOOT_ROOT: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct SpaceSlot {
    used: bool,
    root: usize,
}

struct SpaceTable {
    slots: [SpaceSlot; MAX_SPACES],
}

impl SpaceTable {
    const fn new() -> Self {
        Self {
            slots: [SpaceSlot {
                used: false,
                root: 0,
            }; MAX_SPACES],
        }
    }
}

static SPACES: KernelCell<SpaceTable> = KernelCell::new(SpaceTable::new());

pub fn init() {
    BOOT_ROOT.store(ppn_of_satp(current_satp()), Ordering::Relaxed);
}

pub fn boot_root() -> usize {
    BOOT_ROOT.load(Ordering::Relaxed)
}

fn current_satp() -> usize {
    csr::read::<{ csr::SATP }>()
}

fn ppn_of_satp(satp: usize) -> usize {
    (satp & ((1usize << 44) - 1)) << 12
}

fn satp_for(root: usize) -> usize {
    (8usize << 60) | (root >> 12)
}

fn flush_tlb() {
    unsafe { asm!("sfence.vma", options(nostack)) };
}

fn slot_index(space: *mut c_void) -> Option<usize> {
    if space.is_null() {
        return None;
    }
    let base = SPACES.with(|t| t.slots.as_ptr() as usize);
    let ptr = space as usize;
    if ptr < base {
        return None;
    }
    let delta = ptr - base;
    let size = core::mem::size_of::<SpaceSlot>();
    if !delta.is_multiple_of(size) {
        return None;
    }
    let index = delta / size;
    (index < MAX_SPACES).then_some(index)
}

fn slot_handle(index: usize) -> *mut c_void {
    SPACES.with(|t| core::ptr::addr_of_mut!(t.slots[index]) as *mut c_void)
}

pub fn space_root(space: *mut c_void) -> Option<usize> {
    let index = slot_index(space)?;
    SPACES.with(|t| {
        let slot = t.slots[index];
        slot.used.then_some(slot.root)
    })
}

const fn vpn(va: usize, level: usize) -> usize {
    match level {
        2 => (va >> 30) & 0x1ff,
        1 => (va >> 21) & 0x1ff,
        _ => (va >> 12) & 0x1ff,
    }
}

fn pte_slot(table: usize, index: usize) -> *mut u64 {
    unsafe { (pager::phys_to_kernel(table) as *mut u64).add(index) }
}

fn read_pte(slot: *mut u64) -> usize {
    unsafe { core::ptr::read_volatile(slot) as usize }
}

fn write_pte(slot: *mut u64, value: usize) {
    unsafe { core::ptr::write_volatile(slot, value as u64) };
}

fn check_permissions(perms: u64) -> Result<(), i32> {
    const ALLOWED: u64 = MEM_READ | MEM_WRITE | MEM_EXEC | MEM_USER;
    if perms & !ALLOWED != 0
        || perms & MEM_USER == 0
        || perms & (MEM_READ | MEM_WRITE | MEM_EXEC) == 0
        || (perms & MEM_WRITE != 0 && perms & MEM_READ == 0)
    {
        return Err(-(abi::EINVAL as i32));
    }
    Ok(())
}

fn flags_from_perms(perms: u64) -> usize {
    let mut flags = PTE_V | PTE_U | PTE_A;
    if perms & MEM_READ != 0 {
        flags |= PTE_R;
    }
    if perms & MEM_WRITE != 0 {
        flags |= PTE_W | PTE_D;
    }
    if perms & MEM_EXEC != 0 {
        flags |= PTE_X;
    }
    flags
}

fn perms_from_flags(entry: usize) -> u64 {
    let mut perms = 0;
    if entry & PTE_R != 0 {
        perms |= MEM_READ;
    }
    if entry & PTE_W != 0 {
        perms |= MEM_WRITE;
    }
    if entry & PTE_X != 0 {
        perms |= MEM_EXEC;
    }
    if entry & PTE_U != 0 {
        perms |= MEM_USER;
    }
    perms
}

fn is_leaf(entry: usize) -> bool {
    entry & (PTE_R | PTE_W | PTE_X) != 0
}

fn is_reserved_page(va: usize) -> bool {
    let page = va & !(PAGE_SIZE - 1);
    let rtc = (platform::RTC_BASE as usize) & !(PAGE_SIZE - 1);
    let uart = (platform::UART0_BASE as usize) & !(PAGE_SIZE - 1);
    page == rtc || page == uart
}

fn walk_for_insert(root: usize, va: usize) -> Result<*mut u64, i32> {
    let mut table = root;
    for level in [2usize, 1] {
        let slot = pte_slot(table, vpn(va, level));
        let entry = read_pte(slot);
        if entry & PTE_V == 0 {
            let new_table = pager::alloc_page(PageState::PageTable).ok_or(-(abi::ENOMEM as i32))?;
            write_pte(slot, ((new_table >> 12) << 10) | PTE_V);
            table = new_table;
        } else {
            if is_leaf(entry) {
                return Err(-(abi::EEXIST as i32));
            }
            table = (entry >> 10) << 12;
        }
    }
    Ok(pte_slot(table, vpn(va, 0)))
}

fn find_leaf(root: usize, va: usize) -> Option<*mut u64> {
    let mut table = root;
    for level in [2usize, 1] {
        let entry = read_pte(pte_slot(table, vpn(va, level)));
        if entry & PTE_V == 0 || is_leaf(entry) {
            return None;
        }
        table = (entry >> 10) << 12;
    }
    let slot = pte_slot(table, vpn(va, 0));
    let entry = read_pte(slot);
    (entry & PTE_V != 0).then_some(slot)
}

fn insert_mapping(root: usize, va: usize, pa: usize, perms: u64) -> Result<(), i32> {
    let slot = walk_for_insert(root, va)?;
    if read_pte(slot) & PTE_V != 0 {
        return Err(-(abi::EEXIST as i32));
    }
    write_pte(slot, ((pa >> 12) << 10) | flags_from_perms(perms));
    Ok(())
}

fn map_kernel_page(root: usize, pa: usize) {
    if let Ok(slot) = walk_for_insert(root, pa) {
        let flags = PTE_V | PTE_R | PTE_W | PTE_A | PTE_D;
        write_pte(slot, ((pa >> 12) << 10) | flags);
    }
}

fn table_is_empty(table: usize) -> bool {
    let base = pager::phys_to_kernel(table) as *const u64;
    for index in 0..512 {
        if unsafe { core::ptr::read_volatile(base.add(index)) } != 0 {
            return false;
        }
    }
    true
}

fn prune_empty_tables(root: usize, va: usize) {
    let e2 = read_pte(pte_slot(root, vpn(va, 2)));
    if e2 & PTE_V == 0 || is_leaf(e2) {
        return;
    }
    let l1 = (e2 >> 10) << 12;
    let e1 = read_pte(pte_slot(l1, vpn(va, 1)));
    if e1 & PTE_V == 0 || is_leaf(e1) {
        return;
    }
    let l0 = (e1 >> 10) << 12;
    if table_is_empty(l0) {
        let _ = pager::free_page(l0, PageState::PageTable);
        write_pte(pte_slot(l1, vpn(va, 1)), 0);
    }
    if table_is_empty(l1) {
        let _ = pager::free_page(l1, PageState::PageTable);
        write_pte(pte_slot(root, vpn(va, 2)), 0);
    }
}

fn rollback_range(root: usize, va: usize, count: usize) {
    for i in 0..count {
        let cur = va + i * PAGE_SIZE;
        if let Some(slot) = find_leaf(root, cur) {
            let pa = (read_pte(slot) >> 10) << 12;
            write_pte(slot, 0);
            let _ = pager::free_page(pa, PageState::AddressSpace);
        }
    }
    for i in 0..count {
        prune_empty_tables(root, va + i * PAGE_SIZE);
    }
}

fn destroy_walk(root: usize) {
    for i in 0..256 {
        let e2 = read_pte(pte_slot(root, i));
        if e2 & PTE_V == 0 || is_leaf(e2) {
            continue;
        }
        let l1 = (e2 >> 10) << 12;
        for j in 0..512 {
            let e1 = read_pte(pte_slot(l1, j));
            if e1 & PTE_V == 0 || is_leaf(e1) {
                continue;
            }
            let l0 = (e1 >> 10) << 12;
            for k in 0..512 {
                let e0 = read_pte(pte_slot(l0, k));
                if e0 & PTE_V == 0 {
                    continue;
                }
                let pa = (e0 >> 10) << 12;
                let _ = pager::free_page(pa, PageState::AddressSpace);
            }
            let _ = pager::free_page(l0, PageState::PageTable);
        }
        let _ = pager::free_page(l1, PageState::PageTable);
    }
    let _ = pager::free_page(root, PageState::PageTable);
}

#[unsafe(no_mangle)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn oslab_space_create(space: *mut *mut c_void) -> i32 {
    let addr = space as usize;
    if space.is_null() || !addr.is_multiple_of(8) {
        return -(abi::EINVAL as i32);
    }
    let Some(index) = SPACES.with(|t| t.slots.iter().position(|s| !s.used)) else {
        return -(abi::ENOMEM as i32);
    };
    let Some(root) = pager::alloc_page(PageState::PageTable) else {
        return -(abi::ENOMEM as i32);
    };
    let boot = boot_root();
    let src = pager::phys_to_kernel(boot) as *const u64;
    let dst = pager::phys_to_kernel(root) as *mut u64;
    for i in 256..512 {
        unsafe {
            core::ptr::write_volatile(dst.add(i), core::ptr::read_volatile(src.add(i)));
        }
    }
    map_kernel_page(root, platform::RTC_BASE as usize);
    map_kernel_page(root, platform::UART0_BASE as usize);
    SPACES.with(|t| {
        t.slots[index] = SpaceSlot { used: true, root };
    });
    let handle = slot_handle(index);
    unsafe { space.write(handle) };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_space_destroy(space: *mut c_void) -> i32 {
    let Some(index) = slot_index(space) else {
        return -(abi::EINVAL as i32);
    };
    let Some(root) = SPACES.with(|t| {
        let slot = t.slots[index];
        slot.used.then_some(slot.root)
    }) else {
        return -(abi::EINVAL as i32);
    };
    if ppn_of_satp(current_satp()) == root {
        return -(abi::EBUSY as i32);
    }
    destroy_walk(root);
    SPACES.with(|t| {
        t.slots[index] = SpaceSlot {
            used: false,
            root: 0,
        };
    });
    flush_tlb();
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_space_map(space: *mut c_void, va: u64, pa: u64, permissions: u64) -> i32 {
    let Some(root) = space_root(space) else {
        return -(abi::EINVAL as i32);
    };
    let va = va as usize;
    let pa = pa as usize;
    if !va.is_multiple_of(PAGE_SIZE) || !(USER_START..USER_END).contains(&va) {
        return -(abi::EINVAL as i32);
    }
    if !pa.is_multiple_of(PAGE_SIZE) {
        return -(abi::EINVAL as i32);
    }
    if let Err(err) = check_permissions(permissions) {
        return err;
    }
    if is_reserved_page(va) {
        return -(abi::EEXIST as i32);
    }
    if !pager::change_page_state(pa, PageState::Caller, PageState::AddressSpace) {
        return -(abi::EINVAL as i32);
    }
    match insert_mapping(root, va, pa, permissions) {
        Ok(()) => {
            flush_tlb();
            0
        }
        Err(err) => {
            pager::change_page_state(pa, PageState::AddressSpace, PageState::Caller);
            prune_empty_tables(root, va);
            flush_tlb();
            err
        }
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn oslab_space_unmap(space: *mut c_void, va: u64, physical: *mut u64) -> i32 {
    let addr = physical as usize;
    if physical.is_null() || !addr.is_multiple_of(8) {
        return -(abi::EINVAL as i32);
    }
    let Some(root) = space_root(space) else {
        return -(abi::EINVAL as i32);
    };
    let va = va as usize;
    if !va.is_multiple_of(PAGE_SIZE) || !(USER_START..USER_END).contains(&va) {
        return -(abi::EINVAL as i32);
    }
    let Some(slot) = find_leaf(root, va) else {
        return -(abi::ENOENT as i32);
    };
    let entry = read_pte(slot);
    let pa = (entry >> 10) << 12;
    write_pte(slot, 0);
    flush_tlb();
    let _ = pager::change_page_state(pa, PageState::AddressSpace, PageState::Caller);
    unsafe { physical.write(pa as u64) };
    0
}

#[unsafe(no_mangle)]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn oslab_space_lookup(
    space: *mut c_void,
    va: u64,
    mapping: *mut OslabMapping,
) -> i32 {
    let addr = mapping as usize;
    if mapping.is_null() || !addr.is_multiple_of(8) {
        return -(abi::EINVAL as i32);
    }
    let Some(root) = space_root(space) else {
        return -(abi::EINVAL as i32);
    };
    let va = va as usize;
    if !(USER_START..USER_END).contains(&va) {
        return -(abi::EINVAL as i32);
    }
    let Some(slot) = find_leaf(root, va) else {
        return -(abi::ENOENT as i32);
    };
    let entry = read_pte(slot);
    let pa = ((entry >> 10) << 12) | (va & (PAGE_SIZE - 1));
    let result = OslabMapping {
        physical: pa as u64,
        permissions: perms_from_flags(entry),
        page_bytes: PAGE_SIZE as u64,
    };
    unsafe { mapping.write(result) };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_space_map_zeroed_range(
    space: *mut c_void,
    va: u64,
    pages: u64,
    permissions: u64,
) -> i32 {
    let Some(root) = space_root(space) else {
        return -(abi::EINVAL as i32);
    };
    if let Err(err) = check_permissions(permissions) {
        return err;
    }
    let va = va as usize;
    if !va.is_multiple_of(PAGE_SIZE) || !(USER_START..USER_END).contains(&va) {
        return -(abi::EINVAL as i32);
    }
    let Some(bytes) = (pages as usize).checked_mul(PAGE_SIZE) else {
        return -(abi::EINVAL as i32);
    };
    let Some(end) = va.checked_add(bytes) else {
        return -(abi::EINVAL as i32);
    };
    if end > USER_END {
        return -(abi::EINVAL as i32);
    }
    if pages == 0 {
        return 0;
    }

    let count = pages as usize;
    let mut mapped = 0usize;
    while mapped < count {
        let cur = va + mapped * PAGE_SIZE;
        if is_reserved_page(cur) {
            rollback_range(root, va, mapped);
            flush_tlb();
            return -(abi::EEXIST as i32);
        }
        let Some(pa) = pager::alloc_page(PageState::AddressSpace) else {
            rollback_range(root, va, mapped);
            flush_tlb();
            return -(abi::ENOMEM as i32);
        };
        match insert_mapping(root, cur, pa, permissions) {
            Ok(()) => mapped += 1,
            Err(err) => {
                let _ = pager::free_page(pa, PageState::AddressSpace);
                rollback_range(root, va, mapped);
                prune_empty_tables(root, cur);
                flush_tlb();
                return err;
            }
        }
    }
    flush_tlb();
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_space_activate(space: *mut c_void) -> i32 {
    let target = if space.is_null() {
        boot_root()
    } else {
        match space_root(space) {
            Some(root) => root,
            None => return -(abi::EINVAL as i32),
        }
    };
    let desired = satp_for(target);
    if current_satp() != desired {
        csr::write::<{ csr::SATP }>(desired);
        flush_tlb();
    }
    0
}

fn validate_region(root: usize, user_va: usize, length: usize, write: bool) -> Result<(), i32> {
    if length == 0 {
        return Ok(());
    }
    let end = user_va
        .checked_add(length)
        .ok_or(-(abi::EOVERFLOW as i32))?;
    if user_va < USER_START || end > USER_END {
        return Err(-(abi::EFAULT as i32));
    }
    let mut page = user_va & !(PAGE_SIZE - 1);
    while page < end {
        let Some(slot) = find_leaf(root, page) else {
            return Err(-(abi::EFAULT as i32));
        };
        let perms = perms_from_flags(read_pte(slot));
        if perms & MEM_USER == 0 {
            return Err(-(abi::EFAULT as i32));
        }
        if write {
            if perms & MEM_WRITE == 0 {
                return Err(-(abi::EFAULT as i32));
            }
        } else if perms & MEM_READ == 0 {
            return Err(-(abi::EFAULT as i32));
        }
        page += PAGE_SIZE;
    }
    Ok(())
}

fn prepare_copy(
    space: *mut c_void,
    user_va: u64,
    length: u64,
    write: bool,
) -> Result<(usize, usize, usize), i32> {
    let Some(root) = space_root(space) else {
        return Err(-(abi::EINVAL as i32));
    };
    if length > i64::MAX as u64 {
        return Err(-(abi::EOVERFLOW as i32));
    }
    let end = user_va
        .checked_add(length)
        .ok_or(-(abi::EOVERFLOW as i32))?;
    if length > 0 && (user_va < USER_START as u64 || end > USER_END as u64) {
        return Err(-(abi::EFAULT as i32));
    }
    let va = user_va as usize;
    let len = length as usize;
    validate_region(root, va, len, write)?;
    Ok((root, va, len))
}

fn copy_region(root: usize, user_va: usize, buf: *mut u8, length: usize, write_to_user: bool) {
    let mut offset = 0usize;
    while offset < length {
        let cur = user_va + offset;
        let page = cur & !(PAGE_SIZE - 1);
        let slot = find_leaf(root, page).expect("mapping vanished during copy");
        let pa = (read_pte(slot) >> 10) << 12;
        let page_off = cur & (PAGE_SIZE - 1);
        let chunk = core::cmp::min(PAGE_SIZE - page_off, length - offset);
        let kptr = pager::phys_to_kernel(pa) as *mut u8;
        unsafe {
            if write_to_user {
                core::ptr::copy_nonoverlapping(buf.add(offset), kptr.add(page_off), chunk);
            } else {
                core::ptr::copy_nonoverlapping(kptr.add(page_off), buf.add(offset), chunk);
            }
        }
        offset += chunk;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_space_copy_in(
    space: *mut c_void,
    destination: *mut c_void,
    user_va: u64,
    length: u64,
) -> i64 {
    if length > 0 && destination.is_null() {
        return -abi::EINVAL;
    }
    let (root, va, len) = match prepare_copy(space, user_va, length, false) {
        Ok(v) => v,
        Err(err) => return err as i64,
    };
    if len > 0 {
        copy_region(root, va, destination as *mut u8, len, false);
    }
    len as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_space_copy_out(
    space: *mut c_void,
    user_va: u64,
    source: *const c_void,
    length: u64,
) -> i64 {
    if length > 0 && source.is_null() {
        return -abi::EINVAL;
    }
    let (root, va, len) = match prepare_copy(space, user_va, length, true) {
        Ok(v) => v,
        Err(err) => return err as i64,
    };
    if len > 0 {
        copy_region(root, va, source as *mut u8, len, true);
    }
    len as i64
}
