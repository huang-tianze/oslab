use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::isa::csr::Satp;
use crate::isa::fence::sfence_vma;
use crate::runtime::KernelCell;
use crate::static_assert;

pub const PAGE_SIZE: usize = 4096;
pub const PAGE_SHIFT: usize = 12;
pub const PAGE_ENTRIES: usize = 512;
pub const LEVELS: usize = 3;

const PTE_PPN_SHIFT: usize = 10;
const PTE_PPN_MASK: usize = (1usize << 44) - 1;

pub const PTE_V: usize = 1 << 0;
pub const PTE_R: usize = 1 << 1;
pub const PTE_W: usize = 1 << 2;
pub const PTE_X: usize = 1 << 3;
pub const PTE_U: usize = 1 << 4;
pub const PTE_G: usize = 1 << 5;
pub const PTE_A: usize = 1 << 6;
pub const PTE_D: usize = 1 << 7;
const PTE_LOW_MASK: usize = (1 << 10) - 1;
pub const PTE_RWX: usize = PTE_R | PTE_W | PTE_X;
pub const PTE_KERNEL_RW: usize = PTE_V | PTE_R | PTE_W | PTE_A | PTE_D;

pub const DIRECT_MAP_OFFSET: usize = 0xffff_ffbf_8000_0000;

pub const POOL_START: usize = 0x8602_3000;
pub const POOL_END: usize = 0x9000_0000;
pub const PAGE_COUNT: usize = (POOL_END - POOL_START) / PAGE_SIZE;

pub(crate) const VIRTIO_BASE: usize = 0xffff_ffc0_8000_0000;
pub(crate) const VIRTIO_SLOTS: usize = 8;
const VIRTIO_PHYS_BASE: usize = 0x1000_1000;

pub const SATP_MODE_SV39: usize = 8;

static_assert!(
    core::mem::size_of::<usize>() == 8,
    PAGE_ENTRIES * core::mem::size_of::<usize>() == PAGE_SIZE,
    PAGE_COUNT == 40925
);

#[inline]
pub const fn phys_to_virt(pa: usize) -> usize {
    pa.wrapping_add(DIRECT_MAP_OFFSET)
}

#[inline]
pub const fn virt_to_phys(va: usize) -> usize {
    va.wrapping_sub(DIRECT_MAP_OFFSET)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidAddress,
    Unaligned,
    AlreadyMapped,
    NotMapped,
    OutOfMemory,
    InvalidPermissions,
    InvalidFrame,
    HugePageConflict,
    InvalidLeaf,
}

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pte(u64);

impl Pte {
    pub const EMPTY: Self = Self(0);

    #[inline]
    pub const fn from_raw(raw: usize) -> Self {
        Self(raw as u64)
    }

    #[inline]
    pub const fn raw(self) -> usize {
        self.0 as usize
    }

    #[inline]
    pub const fn valid(self) -> bool {
        self.raw() & PTE_V != 0
    }

    #[inline]
    pub const fn is_leaf(self) -> bool {
        self.valid() && (self.raw() & PTE_RWX) != 0
    }

    #[inline]
    pub const fn is_table(self) -> bool {
        self.valid() && !self.is_leaf()
    }

    #[inline]
    pub const fn ppn(self) -> usize {
        (self.raw() >> PTE_PPN_SHIFT) & PTE_PPN_MASK
    }

    #[inline]
    pub const fn pa(self) -> usize {
        self.ppn() << PAGE_SHIFT
    }

    #[inline]
    pub const fn flags(self) -> usize {
        self.raw() & PTE_LOW_MASK
    }

    #[inline]
    pub const fn table(pa: usize) -> Self {
        let ppn = (pa >> PAGE_SHIFT) & PTE_PPN_MASK;
        Self(((ppn << PTE_PPN_SHIFT) | PTE_V) as u64)
    }

    #[inline]
    pub const fn leaf(pa: usize, flags: usize) -> Self {
        let ppn = (pa >> PAGE_SHIFT) & PTE_PPN_MASK;
        Self(((ppn << PTE_PPN_SHIFT) | (flags & PTE_LOW_MASK)) as u64)
    }
}

#[inline]
const fn vpn(va: usize, level: usize) -> usize {
    (va >> (PAGE_SHIFT + level * 9)) & (PAGE_ENTRIES - 1)
}

#[inline]
pub fn is_canonical(va: usize) -> bool {
    let upper = va >> 39;
    upper == 0 || upper == (1usize << 25) - 1
}

#[inline]
unsafe fn read_entry(table_pa: usize, index: usize) -> Pte {
    let base = phys_to_virt(table_pa) as *const u64;
    let raw = unsafe { core::ptr::read_volatile(base.add(index)) } as usize;
    Pte::from_raw(raw)
}

#[inline]
unsafe fn write_entry(table_pa: usize, index: usize, pte: Pte) {
    let base = phys_to_virt(table_pa) as *mut u64;
    unsafe { core::ptr::write_volatile(base.add(index), pte.raw() as u64) };
}

fn table_is_empty(table_pa: usize) -> bool {
    for index in 0..PAGE_ENTRIES {
        if unsafe { read_entry(table_pa, index) }.valid() {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PageState {
    Free = 0,
    Caller = 1,
    AddressSpace = 2,
    PageTable = 3,
    Dma = 4,
}

struct PageAllocator {
    state: [PageState; PAGE_COUNT],
    cursor: usize,
}

impl PageAllocator {
    const fn new() -> Self {
        Self {
            state: [PageState::Free; PAGE_COUNT],
            cursor: 0,
        }
    }

    fn index_of(pa: usize) -> Option<usize> {
        if !is_pool_page(pa) {
            return None;
        }
        Some((pa - POOL_START) / PAGE_SIZE)
    }

    fn take(&mut self, kind: PageState) -> Option<usize> {
        for step in 0..PAGE_COUNT {
            let mut index = self.cursor + step;
            if index >= PAGE_COUNT {
                index -= PAGE_COUNT;
            }
            if self.state[index] == PageState::Free {
                self.state[index] = kind;
                self.cursor = if index + 1 == PAGE_COUNT {
                    0
                } else {
                    index + 1
                };
                return Some(POOL_START + index * PAGE_SIZE);
            }
        }
        None
    }

    fn release(&mut self, pa: usize, expect: PageState) -> Result<(), Error> {
        let index = Self::index_of(pa).ok_or(Error::InvalidFrame)?;
        if self.state[index] != expect {
            return Err(Error::InvalidFrame);
        }
        self.state[index] = PageState::Free;
        Ok(())
    }
}

static ALLOCATOR: KernelCell<PageAllocator> = KernelCell::new(PageAllocator::new());

#[inline]
pub fn is_pool_page(pa: usize) -> bool {
    (POOL_START..POOL_END).contains(&pa) && pa & (PAGE_SIZE - 1) == 0
}

pub fn page_state(pa: usize) -> Option<PageState> {
    ALLOCATOR.with(|alloc| {
        let index = PageAllocator::index_of(pa)?;
        Some(alloc.state[index])
    })
}

pub fn change_page_state(pa: usize, from: PageState, to: PageState) -> bool {
    ALLOCATOR.with(|alloc| {
        let Some(index) = PageAllocator::index_of(pa) else {
            return false;
        };
        if alloc.state[index] != from {
            return false;
        }
        alloc.state[index] = to;
        true
    })
}

pub fn alloc_page(kind: PageState) -> Option<usize> {
    ALLOCATOR.with(|alloc| {
        let pa = alloc.take(kind)?;
        unsafe { core::ptr::write_bytes(phys_to_virt(pa) as *mut u8, 0, PAGE_SIZE) };
        Some(pa)
    })
}

pub fn free_page(pa: usize, expect: PageState) -> Result<(), Error> {
    ALLOCATOR.with(|alloc| alloc.release(pa, expect))
}

pub(crate) fn alloc_dma(bytes: usize, alignment: usize) -> Option<usize> {
    if bytes == 0 || alignment < PAGE_SIZE || !alignment.is_power_of_two() {
        return None;
    }
    let size = bytes.checked_next_multiple_of(PAGE_SIZE)?;
    let mut pa = POOL_START.checked_next_multiple_of(alignment)?;
    ALLOCATOR.with(|alloc| {
        while pa.checked_add(size)? <= POOL_END {
            let start = (pa - POOL_START) / PAGE_SIZE;
            let pages = &mut alloc.state[start..start + size / PAGE_SIZE];
            if let Some(busy) = pages.iter().position(|&s| s != PageState::Free) {
                pa = (pa + (busy + 1) * PAGE_SIZE).checked_next_multiple_of(alignment)?;
                continue;
            }
            pages.fill(PageState::Dma);
            unsafe { core::ptr::write_bytes(phys_to_virt(pa) as *mut u8, 0, size) };
            return Some(pa);
        }
        None
    })
}

pub(crate) fn free_dma(pa: usize, bytes: usize) -> bool {
    let Some(start) = PageAllocator::index_of(pa) else {
        return false;
    };
    ALLOCATOR.with(|alloc| {
        let Some(pages) = alloc
            .state
            .get_mut(start..start + bytes.div_ceil(PAGE_SIZE))
        else {
            return false;
        };
        if pages.is_empty() || pages.iter().any(|&s| s != PageState::Dma) {
            return false;
        }
        pages.fill(PageState::Free);
        true
    })
}

struct WalkPath {
    tables: [usize; LEVELS],
}

fn walk_existing(root: usize, va: usize) -> Result<WalkPath, Error> {
    if !is_canonical(va) {
        return Err(Error::InvalidAddress);
    }
    let mut tables = [0usize; LEVELS];
    tables[LEVELS - 1] = root;
    for level in [2usize, 1] {
        let entry = unsafe { read_entry(tables[level], vpn(va, level)) };
        if !entry.valid() {
            return Err(Error::NotMapped);
        }
        if entry.is_leaf() {
            return Err(Error::InvalidLeaf);
        }
        tables[level - 1] = entry.pa();
    }
    Ok(WalkPath { tables })
}

pub struct Mapping {
    pub physical: usize,
    pub flags: usize,
    pub page_bytes: usize,
}

pub fn lookup_page(root: usize, va: usize) -> Result<Mapping, Error> {
    let path = walk_existing(root, va)?;
    let leaf = unsafe { read_entry(path.tables[0], vpn(va, 0)) };
    if !leaf.valid() {
        return Err(Error::NotMapped);
    }
    if !leaf.is_leaf() {
        return Err(Error::InvalidLeaf);
    }
    let flags = leaf.flags();
    if flags & PTE_W != 0 && flags & PTE_R == 0 {
        return Err(Error::InvalidLeaf);
    }
    Ok(Mapping {
        physical: leaf.pa() | (va & (PAGE_SIZE - 1)),
        flags,
        page_bytes: PAGE_SIZE,
    })
}

fn rollback_created_tables(created: &[(usize, usize, usize)]) {
    if created.is_empty() {
        return;
    }
    for &(parent, index, table_pa) in created.iter().rev() {
        unsafe { write_entry(parent, index, Pte::EMPTY) };
        let _ = free_page(table_pa, PageState::PageTable);
    }
    flush_tlb();
}

pub fn map_page(root: usize, va: usize, pa: usize, flags: usize) -> Result<(), Error> {
    if !is_canonical(va) {
        return Err(Error::InvalidAddress);
    }
    if va & (PAGE_SIZE - 1) != 0 || pa & (PAGE_SIZE - 1) != 0 {
        return Err(Error::Unaligned);
    }
    if flags & !PTE_LOW_MASK != 0
        || flags & PTE_V == 0
        || flags & PTE_RWX == 0
        || (flags & PTE_W != 0 && flags & PTE_R == 0)
    {
        return Err(Error::InvalidPermissions);
    }
    if (pa >> PAGE_SHIFT) > PTE_PPN_MASK {
        return Err(Error::InvalidFrame);
    }

    let mut created = [(0usize, 0usize, 0usize); LEVELS - 1];
    let mut created_count = 0usize;
    let mut table = root;

    for level in [2usize, 1] {
        let index = vpn(va, level);
        let entry = unsafe { read_entry(table, index) };
        if !entry.valid() {
            let Some(new_table) = alloc_page(PageState::PageTable) else {
                rollback_created_tables(&created[..created_count]);
                return Err(Error::OutOfMemory);
            };
            created[created_count] = (table, index, new_table);
            created_count += 1;
            unsafe { write_entry(table, index, Pte::table(new_table)) };
            table = new_table;
        } else if entry.is_leaf() {
            rollback_created_tables(&created[..created_count]);
            return Err(Error::HugePageConflict);
        } else {
            table = entry.pa();
        }
    }

    let leaf_index = vpn(va, 0);
    let existing = unsafe { read_entry(table, leaf_index) };
    if existing.valid() {
        rollback_created_tables(&created[..created_count]);
        return Err(if existing.is_leaf() {
            Error::AlreadyMapped
        } else {
            Error::InvalidLeaf
        });
    }

    unsafe { write_entry(table, leaf_index, Pte::leaf(pa, flags)) };
    flush_tlb();
    Ok(())
}

pub fn unmap_page(root: usize, va: usize) -> Result<usize, Error> {
    if !is_canonical(va) {
        return Err(Error::InvalidAddress);
    }
    if va & (PAGE_SIZE - 1) != 0 {
        return Err(Error::Unaligned);
    }

    let path = walk_existing(root, va)?;
    let leaf_index = vpn(va, 0);
    let leaf = unsafe { read_entry(path.tables[0], leaf_index) };
    if !leaf.valid() {
        return Err(Error::NotMapped);
    }
    if !leaf.is_leaf() {
        return Err(Error::InvalidLeaf);
    }
    let pa = leaf.pa();
    unsafe { write_entry(path.tables[0], leaf_index, Pte::EMPTY) };

    let mut retired = [0usize; LEVELS - 1];
    let mut retired_count = 0usize;

    if table_is_empty(path.tables[0]) {
        let l1 = path.tables[1];
        unsafe { write_entry(l1, vpn(va, 1), Pte::EMPTY) };
        retired[retired_count] = path.tables[0];
        retired_count += 1;

        if table_is_empty(l1) {
            unsafe { write_entry(path.tables[2], vpn(va, 2), Pte::EMPTY) };
            retired[retired_count] = l1;
            retired_count += 1;
        }
    }

    flush_tlb();
    for &table in &retired[..retired_count] {
        let _ = free_page(table, PageState::PageTable);
    }
    Ok(pa)
}

pub fn flush_tlb() {
    sfence_vma();
}

pub fn current_root() -> usize {
    let satp = Satp::read() as usize;
    (satp & PTE_PPN_MASK) << PAGE_SHIFT
}

pub fn satp_for(root: usize) -> usize {
    (SATP_MODE_SV39 << 60) | (root >> PAGE_SHIFT)
}

pub fn activate(root: usize) {
    let desired = satp_for(root);
    if Satp::read() as usize != desired {
        Satp::write(desired as u64);
        flush_tlb();
    }
}

static BOOT_ROOT: AtomicUsize = AtomicUsize::new(0);
static INITIALIZED: AtomicBool = AtomicBool::new(false);

pub fn boot_root() -> usize {
    BOOT_ROOT.load(Ordering::Relaxed)
}

pub fn init() {
    if INITIALIZED.swap(true, Ordering::SeqCst) {
        return;
    }
    let root = current_root();
    BOOT_ROOT.store(root, Ordering::Relaxed);
    install_pool_direct_map(root).expect("page: failed to install pool direct map");
    install_virtio_map(root).expect("page: failed to map virtio windows");
    flush_tlb();
}

pub fn create_user_root() -> Result<usize, Error> {
    let boot = boot_root();
    if boot == 0 {
        return Err(Error::InvalidFrame);
    }
    let root = alloc_page(PageState::PageTable).ok_or(Error::OutOfMemory)?;
    for index in (PAGE_ENTRIES / 2)..PAGE_ENTRIES {
        let entry = unsafe { read_entry(boot, index) };
        unsafe { write_entry(root, index, entry) };
    }
    Ok(root)
}

pub fn destroy_user_root(root: usize) {
    for i in 0..(PAGE_ENTRIES / 2) {
        let root_entry = unsafe { read_entry(root, i) };
        if !root_entry.valid() || root_entry.is_leaf() {
            continue;
        }
        let l1 = root_entry.pa();
        for j in 0..PAGE_ENTRIES {
            let l1_entry = unsafe { read_entry(l1, j) };
            if !l1_entry.valid() || l1_entry.is_leaf() {
                continue;
            }
            let l0 = l1_entry.pa();
            for k in 0..PAGE_ENTRIES {
                let l0_entry = unsafe { read_entry(l0, k) };
                if !l0_entry.valid() || !l0_entry.is_leaf() {
                    continue;
                }
                let pa = l0_entry.pa();
                if page_state(pa) == Some(PageState::AddressSpace) {
                    let _ = free_page(pa, PageState::AddressSpace);
                }
            }
            let _ = free_page(l0, PageState::PageTable);
        }
        let _ = free_page(l1, PageState::PageTable);
    }
    let _ = free_page(root, PageState::PageTable);
}

const POOL_L1_TABLES: usize = PAGE_COUNT.div_ceil(PAGE_ENTRIES);

#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct PageTablePage {
    entries: [Pte; PAGE_ENTRIES],
}

const EMPTY_PAGE_TABLE: PageTablePage = PageTablePage {
    entries: [Pte::EMPTY; PAGE_ENTRIES],
};

static_assert!(
    core::mem::size_of::<PageTablePage>() == PAGE_SIZE,
    core::mem::align_of::<PageTablePage>() == PAGE_SIZE
);

static VIRTIO_TABLES: KernelCell<[PageTablePage; 2]> = KernelCell::new([EMPTY_PAGE_TABLE; 2]);

fn install_virtio_map(root: usize) -> Result<(), Error> {
    static_assert!(
        vpn(VIRTIO_BASE, 1) == 0,
        vpn(VIRTIO_BASE, 0) == 0,
        VIRTIO_SLOTS <= PAGE_ENTRIES
    );
    let index = vpn(VIRTIO_BASE, 2);
    if unsafe { read_entry(root, index) }.valid() {
        return Err(Error::AlreadyMapped);
    }
    VIRTIO_TABLES.with(|[l1, l0]| {
        for i in 0..VIRTIO_SLOTS {
            l0.entries[i] = Pte::leaf(VIRTIO_PHYS_BASE + i * PAGE_SIZE, PTE_KERNEL_RW);
        }
        l1.entries[0] = Pte::table(virt_to_phys(l0 as *mut _ as usize));
        unsafe { write_entry(root, index, Pte::table(virt_to_phys(l1 as *mut _ as usize))) };
    });
    Ok(())
}

struct DirectMapTables {
    tables: [PageTablePage; POOL_L1_TABLES],
}

static DIRECT_MAP_TABLES: KernelCell<DirectMapTables> = KernelCell::new(DirectMapTables {
    tables: [EMPTY_PAGE_TABLE; POOL_L1_TABLES],
});

fn install_pool_direct_map(root: usize) -> Result<(), Error> {
    let first_va = phys_to_virt(POOL_START);
    let last_va = phys_to_virt(POOL_END - 1);
    let first_l1 = vpn(first_va, 1);
    let last_l1 = vpn(last_va, 1);
    let group_count = last_l1 - first_l1 + 1;
    if group_count > POOL_L1_TABLES {
        return Err(Error::InvalidFrame);
    }

    let root_index = vpn(first_va, 2);
    let kernel_l1_entry = unsafe { read_entry(root, root_index) };
    if !kernel_l1_entry.valid() || kernel_l1_entry.is_leaf() {
        return Err(Error::InvalidFrame);
    }
    let kernel_l1 = kernel_l1_entry.pa();

    let mut group_tables = [0usize; POOL_L1_TABLES];
    let mut needed_tables = 0usize;
    for l1_index in first_l1..=last_l1 {
        let slot = l1_index - first_l1;
        let entry = unsafe { read_entry(kernel_l1, l1_index) };
        if !entry.valid() {
            needed_tables += 1;
            group_tables[slot] = 0;
        } else if entry.is_leaf() {
            return Err(Error::HugePageConflict);
        } else {
            group_tables[slot] = entry.pa();
        }
    }
    if needed_tables > POOL_L1_TABLES {
        return Err(Error::OutOfMemory);
    }

    let mut pa = POOL_START;
    while pa < POOL_END {
        let va = phys_to_virt(pa);
        let slot = vpn(va, 1) - first_l1;
        let l0 = group_tables[slot];
        if l0 != 0 && unsafe { read_entry(l0, vpn(va, 0)) }.valid() {
            return Err(Error::AlreadyMapped);
        }
        pa += PAGE_SIZE;
    }

    DIRECT_MAP_TABLES.with(|storage| {
        for table in storage.tables.iter_mut() {
            for entry in table.entries.iter_mut() {
                *entry = Pte::EMPTY;
            }
        }
        let tables_base = storage.tables.as_mut_ptr() as usize;
        let mut used = 0usize;
        #[allow(clippy::needless_range_loop)]
        for slot in 0..group_count {
            if group_tables[slot] == 0 {
                let table_va = tables_base + used * PAGE_SIZE;
                let table_pa = virt_to_phys(table_va);
                used += 1;
                let l1_index = first_l1 + slot;
                unsafe { write_entry(kernel_l1, l1_index, Pte::table(table_pa)) };
                group_tables[slot] = table_pa;
            }
        }
    });

    let mut pa = POOL_START;
    while pa < POOL_END {
        let va = phys_to_virt(pa);
        let slot = vpn(va, 1) - first_l1;
        let l0 = group_tables[slot];
        unsafe { write_entry(l0, vpn(va, 0), Pte::leaf(pa, PTE_KERNEL_RW)) };
        pa += PAGE_SIZE;
    }
    Ok(())
}

pub fn check_user_writable(root: usize, addr: usize, len: usize) -> Result<(), i64> {
    check_user_access(root, addr, len, PTE_W)
}

pub(crate) fn check_user_readable(root: usize, addr: usize, len: usize) -> Result<(), i64> {
    check_user_access(root, addr, len, PTE_R)
}

fn check_user_access(root: usize, addr: usize, len: usize, permission: usize) -> Result<(), i64> {
    use crate::abi;

    const USER_START: usize = 0x1_0000;
    const USER_END: usize = 0x003f_ffff_0000;

    if len == 0 {
        return Ok(());
    }

    let end = addr.checked_add(len).ok_or(-abi::EOVERFLOW)?;

    if addr < USER_START || end > USER_END {
        return Err(-abi::EFAULT);
    }

    let mut cursor = addr & !(PAGE_SIZE - 1);

    while cursor < end {
        let found = lookup_page(root, cursor).map_err(|_| -abi::EFAULT)?;

        if found.flags & PTE_U == 0 || found.flags & permission == 0 {
            return Err(-abi::EFAULT);
        }

        cursor += PAGE_SIZE;
    }

    Ok(())
}
