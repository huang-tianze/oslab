use crate::{page, platform};

pub enum Error {
    InvalidElf,
    OutOfMemory,
}

const ELF_HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const MAX_PHDRS: usize = 16;
const MAX_SEGMENTS: usize = 16;
const PAGE_SIZE: usize = page::PAGE_SIZE;
const USER_START: usize = 0x0001_0000;
const USER_LIMIT: usize = 0x003f_fffd_f000;
const STACK_TOP: usize = 0x003f_ffff_0000;
const STACK_PAGES: usize = 16;

const PT_NULL: u32 = 0;
const PT_LOAD: u32 = 1;
const PT_PHDR: u32 = 6;
const PT_GNU_STACK: u32 = 0x6474_e551;

const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

const RTC_PAGE: usize = (platform::RTC_BASE as usize) & !(PAGE_SIZE - 1);
const UART_PAGE: usize = (platform::UART0_BASE as usize) & !(PAGE_SIZE - 1);

#[derive(Clone, Copy, Default)]
struct Segment {
    offset: usize,
    vaddr: usize,
    filesz: usize,
    memsz: usize,
    flags: u32,
}

struct ParsedElf {
    entry: usize,
    segments: [Segment; MAX_SEGMENTS],
    count: usize,
    heap_start: usize,
}

pub struct LoadedProgram {
    pub entry: usize,
    pub sp: usize,
    pub argc: usize,
    pub heap_start: usize,
}

fn read_u16(file: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    let bytes: [u8; 2] = file.get(off..end)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32(file: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let bytes: [u8; 4] = file.get(off..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64(file: &[u8], off: usize) -> Option<u64> {
    let end = off.checked_add(8)?;
    let bytes: [u8; 8] = file.get(off..end)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn align_up(value: usize, align: usize) -> Option<usize> {
    value.checked_add(align - 1).map(|v| v & !(align - 1))
}

fn parse_elf(elf: &[u8], size: usize) -> Result<ParsedElf, Error> {
    if size < ELF_HEADER_SIZE || size > elf.len() {
        return Err(Error::InvalidElf);
    }
    let file = &elf[..size];

    if file.get(0..7) != Some(&[0x7f, b'E', b'L', b'F', 2, 1, 1][..]) {
        return Err(Error::InvalidElf);
    }
    if read_u16(file, 16) != Some(2)
        || read_u16(file, 18) != Some(243)
        || read_u32(file, 20) != Some(1)
        || read_u16(file, 52) != Some(ELF_HEADER_SIZE as u16)
        || read_u16(file, 54) != Some(PROGRAM_HEADER_SIZE as u16)
    {
        return Err(Error::InvalidElf);
    }

    let entry = read_u64(file, 24).ok_or(Error::InvalidElf)?;
    if entry & 1 != 0 {
        return Err(Error::InvalidElf);
    }
    let phoff = read_u64(file, 32).ok_or(Error::InvalidElf)?;
    let phnum = read_u16(file, 56).ok_or(Error::InvalidElf)? as usize;
    if phnum == 0 || phnum > MAX_PHDRS || phoff < ELF_HEADER_SIZE as u64 {
        return Err(Error::InvalidElf);
    }
    if phoff > size as u64 {
        return Err(Error::InvalidElf);
    }
    let phoff = phoff as usize;
    let table_bytes = phnum
        .checked_mul(PROGRAM_HEADER_SIZE)
        .ok_or(Error::InvalidElf)?;
    if table_bytes > size - phoff {
        return Err(Error::InvalidElf);
    }

    let mut segments = [Segment::default(); MAX_SEGMENTS];
    let mut count = 0usize;
    let mut next_allowed = USER_START as u64;
    let mut entry_in_exec = false;

    for index in 0..phnum {
        let base = phoff + index * PROGRAM_HEADER_SIZE;
        let p_type = read_u32(file, base).ok_or(Error::InvalidElf)?;
        let p_flags = read_u32(file, base + 4).ok_or(Error::InvalidElf)?;
        let p_offset = read_u64(file, base + 8).ok_or(Error::InvalidElf)?;
        let p_vaddr = read_u64(file, base + 16).ok_or(Error::InvalidElf)?;
        let p_filesz = read_u64(file, base + 32).ok_or(Error::InvalidElf)?;
        let p_memsz = read_u64(file, base + 40).ok_or(Error::InvalidElf)?;
        let p_align = read_u64(file, base + 48).ok_or(Error::InvalidElf)?;

        match p_type {
            PT_NULL | PT_PHDR | PT_GNU_STACK => continue,
            PT_LOAD => {}
            _ => return Err(Error::InvalidElf),
        }

        if p_flags != PF_R && p_flags != (PF_R | PF_X) && p_flags != (PF_R | PF_W) {
            return Err(Error::InvalidElf);
        }
        if p_memsz == 0 || p_filesz > p_memsz {
            return Err(Error::InvalidElf);
        }
        if p_offset > size as u64 || p_filesz > size as u64 - p_offset {
            return Err(Error::InvalidElf);
        }
        if p_vaddr < USER_START as u64 || p_vaddr >= USER_LIMIT as u64 {
            return Err(Error::InvalidElf);
        }
        if p_vaddr % PAGE_SIZE as u64 != 0 {
            return Err(Error::InvalidElf);
        }
        let limit = USER_LIMIT as u64;
        if p_memsz > limit - p_vaddr {
            return Err(Error::InvalidElf);
        }
        let end = p_vaddr + p_memsz;
        let first_page = p_vaddr / PAGE_SIZE as u64;
        let last_page = (end - 1) / PAGE_SIZE as u64;
        let rtc_page = RTC_PAGE as u64 / PAGE_SIZE as u64;
        let uart_page = UART_PAGE as u64 / PAGE_SIZE as u64;
        if (first_page..=last_page).contains(&rtc_page)
            || (first_page..=last_page).contains(&uart_page)
        {
            return Err(Error::InvalidElf);
        }
        if p_align > 1 && (!p_align.is_power_of_two() || p_offset % p_align != p_vaddr % p_align) {
            return Err(Error::InvalidElf);
        }
        let page_end = align_up(end as usize, PAGE_SIZE).ok_or(Error::InvalidElf)? as u64;
        if p_vaddr < next_allowed {
            return Err(Error::InvalidElf);
        }
        next_allowed = page_end;

        if count >= MAX_SEGMENTS {
            return Err(Error::InvalidElf);
        }
        let seg = Segment {
            offset: p_offset as usize,
            vaddr: p_vaddr as usize,
            filesz: p_filesz as usize,
            memsz: p_memsz as usize,
            flags: p_flags,
        };
        if seg.flags & PF_X != 0 && entry >= p_vaddr && entry < p_vaddr + p_filesz {
            entry_in_exec = true;
        }
        segments[count] = seg;
        count += 1;
    }

    if count == 0 || !entry_in_exec {
        return Err(Error::InvalidElf);
    }

    Ok(ParsedElf {
        entry: entry as usize,
        segments,
        count,
        heap_start: next_allowed as usize,
    })
}

pub fn valid_elf(elf: &[u8], size: usize) -> Result<(), Error> {
    parse_elf(elf, size).map(|_| ())
}

fn map_error(err: page::Error) -> Error {
    match err {
        page::Error::OutOfMemory => Error::OutOfMemory,
        _ => Error::InvalidElf,
    }
}

pub fn load_elf(root: usize, elf: &[u8], size: usize) -> Result<LoadedProgram, Error> {
    let parsed = parse_elf(elf, size)?;
    let file = &elf[..size];

    #[allow(clippy::needless_range_loop)]
    for index in 0..parsed.count {
        let seg = parsed.segments[index];
        let mut flags = page::PTE_V | page::PTE_U | page::PTE_A;
        if seg.flags & PF_R != 0 {
            flags |= page::PTE_R;
        }
        if seg.flags & PF_W != 0 {
            flags |= page::PTE_W | page::PTE_D;
        }
        if seg.flags & PF_X != 0 {
            flags |= page::PTE_X;
        }
        let seg_file_end = seg.vaddr + seg.filesz;
        let seg_mem_end = seg.vaddr + seg.memsz;
        let page_end = align_up(seg_mem_end, PAGE_SIZE).ok_or(Error::InvalidElf)?;
        let mut va = seg.vaddr;
        while va < page_end {
            let pa = page::alloc_page(page::PageState::AddressSpace).ok_or(Error::OutOfMemory)?;
            let copy_lo = core::cmp::max(va, seg.vaddr);
            let copy_hi = core::cmp::min(va + PAGE_SIZE, seg_file_end);
            if copy_lo < copy_hi {
                let dst_off = copy_lo - va;
                let src_off = seg.offset + (copy_lo - seg.vaddr);
                let len = copy_hi - copy_lo;
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        file.as_ptr().add(src_off),
                        (page::phys_to_virt(pa) as *mut u8).add(dst_off),
                        len,
                    );
                }
            }
            if let Err(err) = page::map_page(root, va, pa, flags) {
                let _ = page::free_page(pa, page::PageState::AddressSpace);
                return Err(map_error(err));
            }
            va += PAGE_SIZE;
        }
    }

    let stack_flags =
        page::PTE_V | page::PTE_U | page::PTE_A | page::PTE_R | page::PTE_W | page::PTE_D;
    let stack_base = STACK_TOP - STACK_PAGES * PAGE_SIZE;
    let mut va = stack_base;
    while va < STACK_TOP {
        let pa = page::alloc_page(page::PageState::AddressSpace).ok_or(Error::OutOfMemory)?;
        if let Err(err) = page::map_page(root, va, pa, stack_flags) {
            let _ = page::free_page(pa, page::PageState::AddressSpace);
            return Err(map_error(err));
        }
        va += PAGE_SIZE;
    }

    Ok(LoadedProgram {
        entry: parsed.entry,
        sp: STACK_TOP - 0x20,
        argc: 0,
        heap_start: parsed.heap_start,
    })
}
