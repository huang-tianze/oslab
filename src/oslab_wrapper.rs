#![allow(non_snake_case)]

pub(crate) fn create_space_root() -> Result<usize, i32> {
    let root = match crate::page::create_user_root() {
        Ok(root) => root,
        Err(err) => {
            return Err(match err {
                crate::page::Error::OutOfMemory => -(crate::abi::ENOMEM as i32),
                _ => -(crate::abi::EINVAL as i32),
            });
        }
    };
    let rtc = (crate::platform::RTC_BASE as usize) & !(crate::page::PAGE_SIZE - 1);
    let uart = (crate::platform::UART0_BASE as usize) & !(crate::page::PAGE_SIZE - 1);
    let result = crate::page::map_page(root, rtc, rtc, crate::page::PTE_KERNEL_RW)
        .and_then(|()| crate::page::map_page(root, uart, uart, crate::page::PTE_KERNEL_RW));
    if let Err(err) = result {
        crate::page::destroy_user_root(root);
        return Err(match err {
            crate::page::Error::OutOfMemory => -(crate::abi::ENOMEM as i32),
            _ => -(crate::abi::EINVAL as i32),
        });
    }
    if !crate::process::register(root) {
        crate::page::destroy_user_root(root);
        return Err(-(crate::abi::ENOMEM as i32));
    }
    Ok(root)
}

pub(crate) fn space_brk(root: usize, requested: u64) -> u64 {
    let Some((initial, current)) = crate::process::brk_state(root) else {
        return 0;
    };
    if requested == 0 {
        return current as u64;
    }
    if requested < initial as u64 || requested > crate::abi::BRK_MAXIMUM {
        return current as u64;
    }
    let page = crate::page::PAGE_SIZE as u64;
    let align = |v: u64| (v + page - 1) & !(page - 1);
    let old_end = align(current as u64);
    let new_end = align(requested);
    if old_end < new_end {
        let pages = (new_end - old_end) / page;
        let permissions = crate::lab_api::OSLAB_MEM_READ
            | crate::lab_api::OSLAB_MEM_WRITE
            | crate::lab_api::OSLAB_MEM_USER;
        if Lab4::oslab_space_map_zeroed_range(
            root as *mut core::ffi::c_void,
            old_end,
            pages,
            permissions,
        ) != 0
        {
            return current as u64;
        }
    } else if new_end < old_end {
        let mut va = new_end as usize;
        while va < old_end as usize {
            if let Ok(pa) = crate::page::unmap_page(root, va) {
                let _ = crate::page::free_page(pa, crate::page::PageState::AddressSpace);
            }
            va += crate::page::PAGE_SIZE;
        }
    }
    if !crate::process::set_brk_current(root, requested as usize) {
        return current as u64;
    }
    requested
}

mod Lab1 {
    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_uart_put(byte: u8) {
        crate::io::putchar(byte);
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_uart_try_get() -> i32 {
        let mut ch = 0;
        match crate::io::try_getchar(&mut ch) {
            true => ch as i32,
            false => -1,
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_uart_flush() {
        crate::io::flush();
    }
}

mod Lab4 {
    use core::sync::atomic::{AtomicBool, Ordering};

    use crate::{
        abi::*,
        lab_api::{OSLAB_MEM_EXEC, OSLAB_MEM_READ, OSLAB_MEM_USER, OSLAB_MEM_WRITE},
        page, process, scheduler,
    };

    const USER_START: u64 = 0x1_0000;
    const USER_END: u64 = 0x003f_ffff_0000;
    const RTC_PAGE: usize = (crate::platform::RTC_BASE as usize) & !(page::PAGE_SIZE - 1);
    const UART_PAGE: usize = (crate::platform::UART0_BASE as usize) & !(page::PAGE_SIZE - 1);

    static EXECUTING: AtomicBool = AtomicBool::new(false);

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_page_alloc(physical: *mut u64) -> i32 {
        if physical.is_null() || physical as usize & 7 != 0 {
            return -EINVAL as i32;
        }
        let Some(pa) = crate::page::alloc_page(crate::page::PageState::Caller) else {
            return -ENOMEM as i32;
        };
        unsafe { physical.write(pa as u64) };
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_page_free(physical: u64) -> i32 {
        let pa = physical as usize;
        if !crate::page::is_pool_page(pa) {
            return -EINVAL as i32;
        }
        match crate::page::free_page(pa, crate::page::PageState::Caller) {
            Ok(()) => 0,
            Err(_) => -EINVAL as i32,
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_create(space: *mut *mut core::ffi::c_void) -> i32 {
        if space.is_null() || space as usize & 7 != 0 {
            return -(EINVAL as i32);
        }

        let root = match super::create_space_root() {
            Ok(root) => root,
            Err(code) => return code,
        };
        unsafe { space.write(root as *mut core::ffi::c_void) };
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_destroy(space: *mut core::ffi::c_void) -> i32 {
        if space.is_null() {
            return -(EINVAL as i32);
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        if page::current_root() == root {
            return -(EBUSY as i32);
        }
        if process::task_refs(root).unwrap_or(1) != 0 {
            return -(EPERM as i32);
        }
        page::flush_tlb();
        page::destroy_user_root(root);
        process::remove(root);
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_map(
        space: *mut core::ffi::c_void,
        va: u64,
        pa: u64,
        permissions: u64,
    ) -> i32 {
        if space.is_null() {
            return -(EINVAL as i32);
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        if va & (page::PAGE_SIZE as u64 - 1) != 0 || !(USER_START..USER_END).contains(&va) {
            return -(EINVAL as i32);
        }
        if pa & (page::PAGE_SIZE as u64 - 1) != 0 || !page::is_pool_page(pa as usize) {
            return -(EINVAL as i32);
        }
        let allowed = OSLAB_MEM_READ | OSLAB_MEM_WRITE | OSLAB_MEM_EXEC | OSLAB_MEM_USER;
        if permissions & !allowed != 0
            || permissions & OSLAB_MEM_USER == 0
            || permissions & (OSLAB_MEM_READ | OSLAB_MEM_WRITE | OSLAB_MEM_EXEC) == 0
            || (permissions & OSLAB_MEM_WRITE != 0 && permissions & OSLAB_MEM_READ == 0)
        {
            return -(EINVAL as i32);
        }
        let page_va = (va as usize) & !(page::PAGE_SIZE - 1);
        if page_va == RTC_PAGE || page_va == UART_PAGE {
            return -(EEXIST as i32);
        }
        let pa = pa as usize;
        if page::page_state(pa) != Some(page::PageState::Caller) {
            return -(EINVAL as i32);
        }
        let mut flags = page::PTE_V | page::PTE_U | page::PTE_A;
        if permissions & OSLAB_MEM_READ != 0 {
            flags |= page::PTE_R;
        }
        if permissions & OSLAB_MEM_WRITE != 0 {
            flags |= page::PTE_W | page::PTE_D;
        }
        if permissions & OSLAB_MEM_EXEC != 0 {
            flags |= page::PTE_X;
        }
        match page::map_page(root, va as usize, pa, flags) {
            Ok(()) => {
                if !page::change_page_state(
                    pa,
                    page::PageState::Caller,
                    page::PageState::AddressSpace,
                ) {
                    let _ = page::unmap_page(root, va as usize);
                    return -(EINVAL as i32);
                }
                0
            }
            Err(err) => match err {
                page::Error::OutOfMemory => -(ENOMEM as i32),
                page::Error::AlreadyMapped | page::Error::HugePageConflict => -(EEXIST as i32),
                page::Error::NotMapped => -(ENOENT as i32),
                _ => -(EINVAL as i32),
            },
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_unmap(
        space: *mut core::ffi::c_void,
        va: u64,
        physical: *mut u64,
    ) -> i32 {
        if physical.is_null() || physical as usize & 7 != 0 {
            return -(EINVAL as i32);
        }
        if space.is_null() {
            return -(EINVAL as i32);
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        if va & (page::PAGE_SIZE as u64 - 1) != 0 || !(USER_START..USER_END).contains(&va) {
            return -(EINVAL as i32);
        }
        let mapping = match page::lookup_page(root, va as usize) {
            Ok(mapping) => mapping,
            Err(page::Error::NotMapped) => return -(ENOENT as i32),
            Err(_) => return -(EINVAL as i32),
        };
        if mapping.flags & page::PTE_U == 0 {
            return -(ENOENT as i32);
        }
        let page_pa = mapping.physical & !(page::PAGE_SIZE - 1);
        if page::page_state(page_pa) != Some(page::PageState::AddressSpace) {
            return -(ENOENT as i32);
        }
        match page::unmap_page(root, va as usize) {
            Ok(removed) => {
                if !page::change_page_state(
                    removed,
                    page::PageState::AddressSpace,
                    page::PageState::Caller,
                ) {
                    return -(EINVAL as i32);
                }
                unsafe { physical.write(removed as u64) };
                0
            }
            Err(page::Error::NotMapped) => -(ENOENT as i32),
            Err(_) => -(EINVAL as i32),
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_lookup(
        space: *mut core::ffi::c_void,
        va: u64,
        mapping: *mut crate::lab_api::OslabMapping,
    ) -> i32 {
        if mapping.is_null() || mapping as usize & 7 != 0 {
            return -(EINVAL as i32);
        }
        if space.is_null() {
            return -(EINVAL as i32);
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        if !(USER_START..USER_END).contains(&va) {
            return -(EINVAL as i32);
        }
        let found = match page::lookup_page(root, va as usize) {
            Ok(found) => found,
            Err(page::Error::NotMapped) => return -(ENOENT as i32),
            Err(_) => return -(EINVAL as i32),
        };
        let mut permissions = 0;
        if found.flags & page::PTE_R != 0 {
            permissions |= OSLAB_MEM_READ;
        }
        if found.flags & page::PTE_W != 0 {
            permissions |= OSLAB_MEM_WRITE;
        }
        if found.flags & page::PTE_X != 0 {
            permissions |= OSLAB_MEM_EXEC;
        }
        if found.flags & page::PTE_U != 0 {
            permissions |= OSLAB_MEM_USER;
        }
        let result = crate::lab_api::OslabMapping {
            physical: found.physical as u64,
            permissions,
            page_bytes: found.page_bytes as u64,
        };
        unsafe { mapping.write(result) };
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_map_zeroed_range(
        space: *mut core::ffi::c_void,
        va: u64,
        pages: u64,
        permissions: u64,
    ) -> i32 {
        if space.is_null() {
            return -(EINVAL as i32);
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        let allowed = OSLAB_MEM_READ | OSLAB_MEM_WRITE | OSLAB_MEM_EXEC | OSLAB_MEM_USER;
        if permissions & !allowed != 0
            || permissions & OSLAB_MEM_USER == 0
            || permissions & (OSLAB_MEM_READ | OSLAB_MEM_WRITE | OSLAB_MEM_EXEC) == 0
            || (permissions & OSLAB_MEM_WRITE != 0 && permissions & OSLAB_MEM_READ == 0)
        {
            return -(EINVAL as i32);
        }
        if pages == 0 {
            return 0;
        }
        if va & (page::PAGE_SIZE as u64 - 1) != 0 || !(USER_START..USER_END).contains(&va) {
            return -(EINVAL as i32);
        }
        let max_pages = (USER_END - va) / page::PAGE_SIZE as u64;
        if pages > max_pages {
            return -(EINVAL as i32);
        }
        let count = pages as usize;
        for index in 0..count {
            let cur = va + index as u64 * page::PAGE_SIZE as u64;
            let page_va = (cur as usize) & !(page::PAGE_SIZE - 1);
            if page_va == RTC_PAGE || page_va == UART_PAGE {
                return -(EEXIST as i32);
            }
            match page::lookup_page(root, cur as usize) {
                Ok(_) => return -(EEXIST as i32),
                Err(page::Error::NotMapped) => {}
                Err(page::Error::InvalidLeaf | page::Error::HugePageConflict) => {
                    return -(EEXIST as i32);
                }
                Err(_) => return -(EINVAL as i32),
            }
        }
        let mut flags = page::PTE_V | page::PTE_U | page::PTE_A;
        if permissions & OSLAB_MEM_READ != 0 {
            flags |= page::PTE_R;
        }
        if permissions & OSLAB_MEM_WRITE != 0 {
            flags |= page::PTE_W | page::PTE_D;
        }
        if permissions & OSLAB_MEM_EXEC != 0 {
            flags |= page::PTE_X;
        }
        let mut mapped = 0usize;
        while mapped < count {
            let cur = va + mapped as u64 * page::PAGE_SIZE as u64;
            let Some(pa) = page::alloc_page(page::PageState::AddressSpace) else {
                for index in (0..mapped).rev() {
                    let old_va = va + index as u64 * page::PAGE_SIZE as u64;
                    if let Ok(old_pa) = page::unmap_page(root, old_va as usize) {
                        let _ = page::free_page(old_pa, page::PageState::AddressSpace);
                    }
                }
                return -(ENOMEM as i32);
            };
            match page::map_page(root, cur as usize, pa, flags) {
                Ok(()) => mapped += 1,
                Err(err) => {
                    let _ = page::free_page(pa, page::PageState::AddressSpace);
                    for index in (0..mapped).rev() {
                        let old_va = va + index as u64 * page::PAGE_SIZE as u64;
                        if let Ok(old_pa) = page::unmap_page(root, old_va as usize) {
                            let _ = page::free_page(old_pa, page::PageState::AddressSpace);
                        }
                    }
                    return match err {
                        page::Error::OutOfMemory => -(ENOMEM as i32),
                        page::Error::AlreadyMapped | page::Error::HugePageConflict => {
                            -(EEXIST as i32)
                        }
                        _ => -(EINVAL as i32),
                    };
                }
            }
        }
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_copy_in(
        space: *mut core::ffi::c_void,
        destination: *mut core::ffi::c_void,
        user_va: u64,
        length: u64,
    ) -> i64 {
        if space.is_null() {
            return -EINVAL;
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -EINVAL;
        }
        if length > i64::MAX as u64 {
            return -EOVERFLOW;
        }
        if length == 0 {
            return 0;
        }
        let Some(end) = user_va.checked_add(length) else {
            return -EOVERFLOW;
        };
        if user_va < USER_START || end > USER_END {
            return -EFAULT;
        }
        if destination.is_null() {
            return -EINVAL;
        }
        let start = user_va as usize;
        let len = length as usize;
        let end = end as usize;
        let mut cursor = start & !(page::PAGE_SIZE - 1);
        while cursor < end {
            let Ok(found) = page::lookup_page(root, cursor) else {
                return -EFAULT;
            };
            if found.flags & page::PTE_U == 0 || found.flags & page::PTE_R == 0 {
                return -EFAULT;
            }
            cursor += page::PAGE_SIZE;
        }
        let destination = destination as *mut u8;
        let mut done = 0usize;
        while done < len {
            let cur = start + done;
            let page_va = cur & !(page::PAGE_SIZE - 1);
            let page_offset = cur & (page::PAGE_SIZE - 1);
            let Ok(found) = page::lookup_page(root, page_va) else {
                return -EFAULT;
            };
            let page_pa = found.physical & !(page::PAGE_SIZE - 1);
            let chunk = core::cmp::min(page::PAGE_SIZE - page_offset, len - done);
            let kernel_page = page::phys_to_virt(page_pa) as *const u8;
            unsafe {
                core::ptr::copy_nonoverlapping(
                    kernel_page.add(page_offset),
                    destination.add(done),
                    chunk,
                );
            }
            done += chunk;
        }
        len as i64
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_copy_out(
        space: *mut core::ffi::c_void,
        user_va: u64,
        source: *const core::ffi::c_void,
        length: u64,
    ) -> i64 {
        if space.is_null() {
            return -EINVAL;
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -EINVAL;
        }
        if length > i64::MAX as u64 {
            return -EOVERFLOW;
        }
        if length == 0 {
            return 0;
        }
        let Some(end) = user_va.checked_add(length) else {
            return -EOVERFLOW;
        };
        if user_va < USER_START || end > USER_END {
            return -EFAULT;
        }
        if source.is_null() {
            return -EINVAL;
        }
        let start = user_va as usize;
        let len = length as usize;
        let end = end as usize;
        let mut cursor = start & !(page::PAGE_SIZE - 1);
        while cursor < end {
            let Ok(found) = page::lookup_page(root, cursor) else {
                return -EFAULT;
            };
            if found.flags & page::PTE_U == 0 || found.flags & page::PTE_W == 0 {
                return -EFAULT;
            }
            cursor += page::PAGE_SIZE;
        }
        let source = source as *const u8;
        let mut done = 0usize;
        while done < len {
            let cur = start + done;
            let page_va = cur & !(page::PAGE_SIZE - 1);
            let page_offset = cur & (page::PAGE_SIZE - 1);
            let Ok(found) = page::lookup_page(root, page_va) else {
                return -EFAULT;
            };
            let page_pa = found.physical & !(page::PAGE_SIZE - 1);
            let chunk = core::cmp::min(page::PAGE_SIZE - page_offset, len - done);
            let kernel_page = page::phys_to_virt(page_pa) as *mut u8;
            unsafe {
                core::ptr::copy_nonoverlapping(
                    source.add(done),
                    kernel_page.add(page_offset),
                    chunk,
                );
            }
            done += chunk;
        }
        len as i64
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_activate(space: *mut core::ffi::c_void) -> i32 {
        if space.is_null() {
            let root = page::boot_root();
            if root == 0 {
                return -(EINVAL as i32);
            }
            page::activate(root);
            return 0;
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        page::activate(root);
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_execute(
        space: *mut core::ffi::c_void,
        entry: u64,
        sp: u64,
        out: *mut crate::lab_api::OslabUserResult,
    ) -> i32 {
        if out.is_null() || out as usize & 7 != 0 {
            return -(EINVAL as i32);
        }
        if space.is_null() {
            return -(EINVAL as i32);
        }
        let root = space as usize;
        if !page::is_pool_page(root) || page::page_state(root) != Some(page::PageState::PageTable) {
            return -(EINVAL as i32);
        }
        if !(USER_START..USER_END).contains(&entry) || entry & 1 != 0 {
            return -(EINVAL as i32);
        }
        if !(USER_START..=USER_END).contains(&sp) || sp & 15 != 0 {
            return -(EINVAL as i32);
        }
        if EXECUTING.swap(true, Ordering::SeqCst) {
            return -(EBUSY as i32);
        }

        let id = match scheduler::add_task(root, entry as usize, sp as usize, 0, 0, false) {
            Ok(id) => id,
            Err(code) => {
                EXECUTING.store(false, Ordering::SeqCst);
                return code;
            }
        };
        if let Err(code) = scheduler::wait_for_exit(id) {
            EXECUTING.store(false, Ordering::SeqCst);
            return code;
        }
        let Some(exit) = scheduler::reap_task(id) else {
            EXECUTING.store(false, Ordering::SeqCst);
            return -(crate::abi::ENOENT as i32);
        };
        let result = if exit.reason == 1 && !(0..=i32::MAX as i64).contains(&exit.status) {
            crate::lab_api::OslabUserResult {
                status: -EINVAL,
                reason: 2,
            }
        } else {
            crate::lab_api::OslabUserResult {
                status: exit.status,
                reason: exit.reason as u64,
            }
        };
        unsafe { out.write(result) };
        EXECUTING.store(false, Ordering::SeqCst);
        0
    }
}

mod Lab5 {

    use crate::{abi::*, elf, page, process, scheduler};

    fn map_elf_error(err: elf::Error) -> i32 {
        match err {
            elf::Error::InvalidElf => -(ENOEXEC as i32),
            elf::Error::OutOfMemory => -(ENOMEM as i32),
            elf::Error::StackWrite => -(EFAULT as i32),
            elf::Error::InvalidArgs => -(EINVAL as i32),
        }
    }

    fn create_task(image: &[u8], args: &[&str]) -> Result<u64, i32> {
        let parsed = elf::parse_elf(image).map_err(map_elf_error)?;
        let root = super::create_space_root()?;

        let result = (|| {
            let loaded = elf::load_elf(root, &parsed, args).map_err(map_elf_error)?;
            let rc = process::init_brk(root, loaded.heap_start);
            if rc != 0 {
                return Err(rc);
            }
            scheduler::add_task(root, loaded.entry, loaded.sp, 0, loaded.argc, true)
        })();

        if result.is_err() {
            page::flush_tlb();
            page::destroy_user_root(root);
            process::remove(root);
        }
        result
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_create(elf_ptr: *const u8, bytes: u64, task: *mut u64) -> i32 {
        if task.is_null() || task as usize & 7 != 0 {
            return -(EINVAL as i32);
        }
        unsafe { task.write(0) };
        if elf_ptr.is_null() || bytes > i64::MAX as u64 {
            return -(EINVAL as i32);
        }
        let image = unsafe { core::slice::from_raw_parts(elf_ptr, bytes as usize) };
        let id = match create_task(image, &[]) {
            Ok(id) => id,
            Err(code) => return code,
        };
        unsafe { task.write(id) };
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_create_args(
        elf: *const u8,
        bytes: u64,
        argc: u64,
        argv: *const crate::lab_api::OslabArgument,
        out_task: *mut u64,
    ) -> i32 {
        if out_task.is_null() || !out_task.is_aligned() {
            return -(EINVAL as i32);
        }
        unsafe { out_task.write(0) };
        if elf.is_null() || bytes > i64::MAX as u64 {
            return -(EINVAL as i32);
        }
        let image = unsafe { core::slice::from_raw_parts(elf, bytes as usize) };

        let mut args = [""; USER_ARGC_MAX as usize];
        if argc == 0 || argc > USER_ARGC_MAX as u64 {
            return -(EINVAL as i32);
        }
        if argv.is_null() || !argv.is_aligned() {
            return -(EINVAL as i32);
        }
        let descriptors = unsafe { core::slice::from_raw_parts(argv, argc as usize) };
        let mut total = 0usize;
        for (i, arg) in descriptors.iter().enumerate() {
            if arg.length > USER_ARG_BYTES_MAX as u64 {
                return -(EINVAL as i32);
            }
            let len = arg.length as usize;

            total += len + 1;
            if total > USER_ARG_TOTAL_BYTES_MAX as usize {
                return -(EINVAL as i32);
            }
            if len == 0 {
                args[i] = "";
                continue;
            }
            if arg.bytes.is_null() {
                return -(EINVAL as i32);
            }
            let data = unsafe { core::slice::from_raw_parts(arg.bytes, len) };
            if data.contains(&0) {
                return -(EINVAL as i32);
            }

            let Ok(s) = core::str::from_utf8(data) else {
                return -(EINVAL as i32);
            };
            args[i] = s;
        }

        let id = match create_task(image, &args[..argc as usize]) {
            Ok(id) => id,
            Err(code) => return code,
        };
        unsafe { out_task.write(id) };

        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_address_space(
        task: u64,
        out_space: *mut *mut core::ffi::c_void,
    ) -> i32 {
        if out_space.is_null() || out_space as usize & 7 != 0 {
            return -(EINVAL as i32);
        }
        match scheduler::task_root(task) {
            Some(root) => {
                unsafe { out_space.write(root as *mut core::ffi::c_void) };
                0
            }
            None => -(ENOENT as i32),
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_run_once() -> i32 {
        scheduler::run_once()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_run() -> i32 {
        scheduler::run_all()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_join(task: u64, status: *mut i32, reason: *mut u32) -> i32 {
        if status.is_null() || reason.is_null() {
            return -(EINVAL as i32);
        }
        if let Err(code) = scheduler::wait_for_exit(task) {
            return code;
        }
        let Some(exit) = scheduler::reap_task(task) else {
            return -(ENOENT as i32);
        };
        let out_status = if exit.reason == 1 {
            (exit.status & 0xff) as i32
        } else {
            exit.status as i32
        };
        unsafe {
            status.write(out_status);
            reason.write(exit.reason);
        }
        0
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_task_set_stdin_owner(task: u64) -> i32 {
        scheduler::set_stdin_owner(task)
    }
}

mod Lab6 {
    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_brk_init(space: *mut core::ffi::c_void, initial: u64) -> i32 {
        crate::process::init_brk(space as usize, initial as usize)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_space_brk(space: *mut core::ffi::c_void, requested: u64) -> u64 {
        super::space_brk(space as usize, requested)
    }
}

mod Lab8 {
    use crate::{abi, mq, scheduler};

    fn valid_actor(id: u64) -> bool {
        id == 0 || scheduler::is_live(id)
    }

    /// `queue` 必须是非空、对齐且可写的内核指针
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn oslab_mq_create(owner: u64, queue: *mut u64) -> i32 {
        if queue.is_null() || !queue.is_aligned() {
            return -abi::EINVAL as i32;
        }
        unsafe { queue.write(0) };
        if !valid_actor(owner) {
            return -abi::EINVAL as i32;
        }
        match mq::create(owner) {
            Ok(id) => {
                unsafe { queue.write(id) };
                0
            }
            Err(code) => code as i32,
        }
    }

    /// 非空且对齐的 `message` 必须指向本次调用期间可读的内核消息。
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn oslab_mq_send(
        source: u64,
        queue: u64,
        message: *const abi::oslab_mq_message,
    ) -> i32 {
        if !valid_actor(source) || message.is_null() || !message.is_aligned() {
            return -abi::EINVAL as i32;
        }
        let input = mq::Input::Kernel(unsafe { &*message });
        mq::send(source, queue, input).map_or_else(|code| code as i32, |()| 0)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_mq_destroy(owner: u64, queue: u64) -> i32 {
        if !valid_actor(owner) {
            return -abi::EINVAL as i32;
        }
        mq::destroy(owner, queue).map_or_else(|code| code as i32, |()| 0)
    }
}

mod Lab9 {
    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_minifs_mount(image: *mut core::ffi::c_void, bytes: u64) -> i32 {
        crate::fs::mount(image as *mut u8, bytes)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_minifs_unmount() -> i32 {
        crate::fs::unmount()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn oslab_minifs_lookup(
        name: *const u8,
        name_bytes: u64,
        file: *mut *const u8,
        bytes: *mut u64,
    ) -> i32 {
        unsafe { crate::fs::lookup(name, name_bytes, file, bytes) }
    }
}
