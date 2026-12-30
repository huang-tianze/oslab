use crate::abi::*;
use crate::static_assert;
use oslab_runtime::KernelCell;

const HEADER_SIZE: u64 = 64;
const ENTRY_SIZE: u64 = 64;
const NAME_BYTES: usize = 48;
const PAGE_SIZE: u64 = 4096;
const DEFAULT_SLOT_SIZE: u64 = 4096;

const ENTRY_STATE_FREE: u8 = 0;
const ENTRY_STATE_USED: u8 = 1;

static_assert! {
    core::mem::size_of::<oslab_file_info>() == 56,
    core::mem::offset_of!(oslab_file_info, name_length) == 0,
    core::mem::offset_of!(oslab_file_info, file_length) == 4,
    core::mem::offset_of!(oslab_file_info, name) == 8,
}

#[derive(Clone, Copy)]
struct Mount {
    image: usize,
    entry_count: u32,
    slot_size: u32,
}

static MOUNTED: KernelCell<Option<Mount>> = KernelCell::new(None);

#[inline]
const fn entry_offset(index: u32) -> u64 {
    HEADER_SIZE + (index as u64) * ENTRY_SIZE
}

#[inline]
unsafe fn read_u8(base: *const u8, offset: usize) -> u8 {
    unsafe { core::ptr::read_volatile(base.add(offset)) }
}

#[inline]
unsafe fn read_u16(base: *const u8, offset: usize) -> u16 {
    let mut value = 0u16;
    for i in 0..2 {
        value |= (unsafe { read_u8(base, offset + i) } as u16) << (8 * i);
    }
    value
}

#[inline]
unsafe fn read_u32(base: *const u8, offset: usize) -> u32 {
    let mut value = 0u32;
    for i in 0..4 {
        value |= (unsafe { read_u8(base, offset + i) } as u32) << (8 * i);
    }
    value
}

#[inline]
unsafe fn read_u64(base: *const u8, offset: usize) -> u64 {
    let mut value = 0u64;
    for i in 0..8 {
        value |= (unsafe { read_u8(base, offset + i) } as u64) << (8 * i);
    }
    value
}

#[inline]
unsafe fn write_u8(base: *mut u8, offset: usize, value: u8) {
    unsafe { core::ptr::write_volatile(base.add(offset), value) }
}

#[inline]
unsafe fn write_u32(base: *mut u8, offset: usize, value: u32) {
    for i in 0..4 {
        unsafe { write_u8(base, offset + i, (value >> (8 * i)) as u8) }
    }
}

#[inline]
unsafe fn zero_bytes(base: *mut u8, offset: usize, count: usize) {
    for i in 0..count {
        unsafe { write_u8(base, offset + i, 0) }
    }
}

fn align_up(value: u64, alignment: u64) -> Option<u64> {
    let mask = alignment - 1;
    value.checked_add(mask).map(|v| v & !mask)
}

fn valid_name_bytes(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > NAME_BYTES {
        return false;
    }
    for (index, &byte) in name.iter().enumerate() {
        let alnum = byte.is_ascii_lowercase() || byte.is_ascii_uppercase() || byte.is_ascii_digit();
        if alnum {
            continue;
        }
        if index != 0 && (byte == b'.' || byte == b'_' || byte == b'-') {
            continue;
        }
        return false;
    }
    true
}

unsafe fn entry_name_matches(base: *const u8, offset: usize, name: &[u8]) -> bool {
    if unsafe { read_u8(base, offset + 1) } as usize != name.len() {
        return false;
    }
    for (index, &byte) in name.iter().enumerate() {
        if unsafe { read_u8(base, offset + 8 + index) } != byte {
            return false;
        }
    }
    true
}

fn validate(image: usize, bytes: u64) -> Option<Mount> {
    if image == 0 || bytes < HEADER_SIZE {
        return None;
    }
    let base = image as *const u8;
    for (index, &expected) in MINIFS_MAGIC.iter().enumerate() {
        if unsafe { read_u8(base, index) } != expected {
            return None;
        }
    }
    if unsafe { read_u16(base, 8) } as u32 != MINIFS_VERSION
        || unsafe { read_u16(base, 10) } as u32 != MINIFS_HEADER_SIZE
        || unsafe { read_u16(base, 12) } as u32 != MINIFS_ENTRY_SIZE
        || unsafe { read_u16(base, 14) } as u32 != MINIFS_NAME_BYTES
        || unsafe { read_u32(base, 48) } != 0
        || unsafe { read_u32(base, 52) } != 0
        || unsafe { read_u64(base, 56) } != 0
    {
        return None;
    }
    let entry_count = unsafe { read_u32(base, 16) };
    let slot_size = unsafe { read_u32(base, 20) };
    if entry_count == 0 {
        return None;
    }
    if (slot_size as u64) < DEFAULT_SLOT_SIZE || !(slot_size as u64).is_multiple_of(PAGE_SIZE) {
        return None;
    }
    if unsafe { read_u64(base, 24) } != HEADER_SIZE {
        return None;
    }
    let table_end = HEADER_SIZE.checked_add((entry_count as u64).checked_mul(ENTRY_SIZE)?)?;
    let data_offset = align_up(table_end, PAGE_SIZE)?;
    if unsafe { read_u64(base, 32) } != data_offset || data_offset > bytes {
        return None;
    }
    let declared_size = unsafe { read_u64(base, 40) };
    if declared_size != bytes {
        return None;
    }
    let mut padding = table_end;
    while padding < data_offset {
        if unsafe { read_u8(base, padding as usize) } != 0 {
            return None;
        }
        padding += 1;
    }

    let mut next = data_offset;
    for index in 0..entry_count {
        let offset = entry_offset(index) as usize;
        let state = unsafe { read_u8(base, offset) };
        let name_length = unsafe { read_u8(base, offset + 1) } as usize;
        let reserved0 = unsafe { read_u16(base, offset + 2) };
        let file_length = unsafe { read_u32(base, offset + 4) };
        let slot_offset = unsafe { read_u32(base, offset + 56) };
        let capacity = unsafe { read_u32(base, offset + 60) };

        match state {
            ENTRY_STATE_FREE => {
                for byte in 0..56usize {
                    if unsafe { read_u8(base, offset + byte) } != 0 {
                        return None;
                    }
                }
            }
            ENTRY_STATE_USED => {
                if reserved0 != 0 || name_length == 0 || name_length > NAME_BYTES {
                    return None;
                }
                let mut name = [0u8; NAME_BYTES];
                for (i, slot) in name.iter_mut().enumerate() {
                    *slot = unsafe { read_u8(base, offset + 8 + i) };
                }
                if !valid_name_bytes(&name[..name_length]) {
                    return None;
                }
                for &tail in &name[name_length..] {
                    if tail != 0 {
                        return None;
                    }
                }
                if file_length > capacity {
                    return None;
                }
                for previous in 0..index {
                    let previous_offset = entry_offset(previous) as usize;
                    if unsafe { read_u8(base, previous_offset) } == ENTRY_STATE_USED
                        && unsafe {
                            entry_name_matches(base, previous_offset, &name[..name_length])
                        }
                    {
                        return None;
                    }
                }
            }
            _ => return None,
        }

        if slot_offset as u64 != next {
            return None;
        }
        let capacity64 = capacity as u64;
        if capacity64 == 0 || !capacity64.is_multiple_of(PAGE_SIZE) {
            return None;
        }
        let next_after = next.checked_add(capacity64)?;
        if next_after > bytes {
            return None;
        }
        next = next_after;
    }
    if next != bytes {
        return None;
    }
    Some(Mount {
        image,
        entry_count,
        slot_size,
    })
}

fn mounted() -> Option<Mount> {
    MOUNTED.with(|slot| *slot)
}

pub fn mount(image: *mut u8, bytes: u64) -> i32 {
    let Some(validated) = validate(image as usize, bytes) else {
        return -(EINVAL as i32);
    };
    MOUNTED.with(|slot| *slot = Some(validated));
    0
}

pub fn unmount() -> i32 {
    MOUNTED.with(|slot| *slot = None);
    0
}

fn find_entry(mount: &Mount, name: &[u8]) -> Option<u32> {
    let base = mount.image as *const u8;
    for index in 0..mount.entry_count {
        let offset = entry_offset(index) as usize;
        if unsafe { read_u8(base, offset) } == ENTRY_STATE_USED
            && unsafe { entry_name_matches(base, offset, name) }
        {
            return Some(index);
        }
    }
    None
}

fn write_lookup_outputs(file: *mut *const u8, bytes: *mut u64, ptr: *const u8, len: u64) {
    unsafe {
        core::ptr::write_unaligned(file, ptr);
        core::ptr::write_unaligned(bytes, len);
    }
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn lookup(
    name: *const u8,
    name_bytes: u64,
    file: *mut *const u8,
    bytes: *mut u64,
) -> i32 {
    if name.is_null()
        || file.is_null()
        || bytes.is_null()
        || name_bytes == 0
        || name_bytes > NAME_BYTES as u64
    {
        return -(EINVAL as i32);
    }
    let mut copy = [0u8; NAME_BYTES];
    for (index, slot) in copy.iter_mut().take(name_bytes as usize).enumerate() {
        *slot = unsafe { core::ptr::read_volatile(name.add(index)) };
    }
    let name_slice = &copy[..name_bytes as usize];
    if !valid_name_bytes(name_slice) {
        return -(EINVAL as i32);
    }
    let Some(mount) = mounted() else {
        write_lookup_outputs(file, bytes, core::ptr::null(), 0);
        return -(ENOENT as i32);
    };
    let Some(index) = find_entry(&mount, name_slice) else {
        write_lookup_outputs(file, bytes, core::ptr::null(), 0);
        return -(ENOENT as i32);
    };
    let base = mount.image as *const u8;
    let offset = entry_offset(index) as usize;
    let file_len = unsafe { read_u32(base, offset + 4) } as u64;
    let data_offset = unsafe { read_u32(base, offset + 56) } as u64;
    let content = (mount.image as u64).wrapping_add(data_offset) as *const u8;
    write_lookup_outputs(file, bytes, content, file_len);
    0
}

pub(crate) fn read_user_name(
    root: usize,
    name_va: u64,
    name_len: u64,
) -> Result<[u8; NAME_BYTES], i64> {
    if name_len == 0 {
        return Err(-EINVAL);
    }
    if name_len > NAME_BYTES as u64 {
        return Err(-ENAMETOOLONG);
    }
    let mut buffer = [0u8; NAME_BYTES];
    let copied = unsafe {
        crate::lab_api::oslab_space_copy_in(
            root as *mut core::ffi::c_void,
            buffer.as_mut_ptr() as *mut core::ffi::c_void,
            name_va,
            name_len,
        )
    };
    if copied < 0 {
        return Err(copied);
    }
    if copied != name_len as i64 {
        return Err(-EFAULT);
    }
    if !valid_name_bytes(&buffer[..name_len as usize]) {
        return Err(-EINVAL);
    }
    Ok(buffer)
}

pub fn sys_create(root: usize, name_va: u64, name_len: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    let name = match read_user_name(root, name_va, name_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let name_slice = &name[..name_len as usize];
    if find_entry(&mount, name_slice).is_some() {
        return -EEXIST;
    }
    let base = mount.image as *const u8;
    let mut chosen = None;
    for index in 0..mount.entry_count {
        let offset = entry_offset(index) as usize;
        if unsafe { read_u8(base, offset) } == ENTRY_STATE_FREE
            && unsafe { read_u32(base, offset + 60) } == mount.slot_size
        {
            chosen = Some(index);
            break;
        }
    }
    let Some(index) = chosen else {
        return -ENOSPC;
    };
    let offset = entry_offset(index) as usize;
    let image = mount.image as *mut u8;
    unsafe {
        zero_bytes(image, offset, 56);
        write_u8(image, offset, ENTRY_STATE_USED);
        write_u8(image, offset + 1, name_len as u8);
        for (i, &byte) in name_slice.iter().enumerate() {
            write_u8(image, offset + 8 + i, byte);
        }
    }
    0
}

pub fn sys_delete(root: usize, name_va: u64, name_len: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    let name = match read_user_name(root, name_va, name_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let Some(index) = find_entry(&mount, &name[..name_len as usize]) else {
        return -ENOENT;
    };
    let offset = entry_offset(index) as usize;
    let image = mount.image as *mut u8;
    unsafe { zero_bytes(image, offset, 56) };
    0
}

pub fn sys_read(root: usize, name_va: u64, name_len: u64, buffer_va: u64, capacity: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    let name = match read_user_name(root, name_va, name_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let Some(index) = find_entry(&mount, &name[..name_len as usize]) else {
        return -ENOENT;
    };
    let base = mount.image as *const u8;
    let offset = entry_offset(index) as usize;
    let file_len = unsafe { read_u32(base, offset + 4) } as u64;
    if capacity < file_len {
        return -EMSGSIZE;
    }
    if file_len == 0 {
        return 0;
    }
    let data_offset = unsafe { read_u32(base, offset + 56) } as u64;
    let source = (mount.image as u64).wrapping_add(data_offset) as *const core::ffi::c_void;
    let copied = unsafe {
        crate::lab_api::oslab_space_copy_out(
            root as *mut core::ffi::c_void,
            buffer_va,
            source,
            file_len,
        )
    };
    if copied < 0 {
        return copied;
    }
    if copied != file_len as i64 {
        return -EFAULT;
    }
    file_len as i64
}

pub fn sys_write(root: usize, name_va: u64, name_len: u64, buffer_va: u64, length: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    let name = match read_user_name(root, name_va, name_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let Some(index) = find_entry(&mount, &name[..name_len as usize]) else {
        return -ENOENT;
    };
    let base = mount.image as *mut u8;
    let offset = entry_offset(index) as usize;
    let capacity = unsafe { read_u32(base as *const u8, offset + 60) } as u64;
    if length > capacity {
        return -EFBIG;
    }
    if length > 0 {
        let data_offset = unsafe { read_u32(base as *const u8, offset + 56) } as usize;
        let destination = unsafe { base.add(data_offset) } as *mut core::ffi::c_void;
        let copied = unsafe {
            crate::lab_api::oslab_space_copy_in(
                root as *mut core::ffi::c_void,
                destination,
                buffer_va,
                length,
            )
        };
        if copied < 0 {
            return copied;
        }
        if copied != length as i64 {
            return -EFAULT;
        }
    }
    unsafe { write_u32(base, offset + 4, length as u32) };
    0
}

fn write_file_info(root: usize, out_va: u64, mount: &Mount, offset: usize) -> i64 {
    let base = mount.image as *const u8;
    let name_length = unsafe { read_u8(base, offset + 1) } as usize;
    let file_length = unsafe { read_u32(base, offset + 4) };
    let mut info = oslab_file_info {
        name_length: name_length as u32,
        file_length,
        name: [0u8; NAME_BYTES],
    };
    for (i, slot) in info.name.iter_mut().take(name_length).enumerate() {
        *slot = unsafe { read_u8(base, offset + 8 + i) };
    }
    let copied = unsafe {
        crate::lab_api::oslab_space_copy_out(
            root as *mut core::ffi::c_void,
            out_va,
            &info as *const oslab_file_info as *const core::ffi::c_void,
            core::mem::size_of::<oslab_file_info>() as u64,
        )
    };
    if copied < 0 {
        return copied;
    }
    if copied != core::mem::size_of::<oslab_file_info>() as i64 {
        return -EFAULT;
    }
    0
}

pub fn sys_next(root: usize, cursor: u64, out_va: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    if cursor > mount.entry_count as u64 {
        return -EINVAL;
    }
    let base = mount.image as *const u8;
    let mut index = cursor as u32;
    while index < mount.entry_count {
        let offset = entry_offset(index) as usize;
        if unsafe { read_u8(base, offset) } == ENTRY_STATE_USED {
            let result = write_file_info(root, out_va, &mount, offset);
            if result < 0 {
                return result;
            }
            return index as i64 + 1;
        }
        index += 1;
    }
    0
}

pub fn sys_stat(root: usize, name_va: u64, name_len: u64, out_va: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    let name = match read_user_name(root, name_va, name_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let Some(index) = find_entry(&mount, &name[..name_len as usize]) else {
        return -ENOENT;
    };
    let offset = entry_offset(index) as usize;
    write_file_info(root, out_va, &mount, offset)
}

pub fn sys_rename(root: usize, old_va: u64, old_len: u64, new_va: u64, new_len: u64) -> i64 {
    let Some(mount) = mounted() else {
        return -ENOENT;
    };
    let old_name = match read_user_name(root, old_va, old_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let new_name = match read_user_name(root, new_va, new_len) {
        Ok(name) => name,
        Err(code) => return code,
    };
    let old_slice = &old_name[..old_len as usize];
    let new_slice = &new_name[..new_len as usize];
    let Some(old_index) = find_entry(&mount, old_slice) else {
        return -ENOENT;
    };
    if let Some(existing) = find_entry(&mount, new_slice) {
        if existing != old_index {
            return -EEXIST;
        }
        return 0;
    }
    let offset = entry_offset(old_index) as usize;
    let image = mount.image as *mut u8;
    unsafe {
        write_u8(image, offset + 1, new_len as u8);
        zero_bytes(image, offset + 8, NAME_BYTES);
        for (i, &byte) in new_slice.iter().enumerate() {
            write_u8(image, offset + 8 + i, byte);
        }
    }
    0
}
