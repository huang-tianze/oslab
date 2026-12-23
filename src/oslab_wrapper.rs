#![allow(non_snake_case)]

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
        page::{self, create_user_root},
        process, scheduler,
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

        let root = match create_user_root() {
            Ok(root) => root,
            Err(err) => {
                return match err {
                    crate::page::Error::OutOfMemory => -(ENOMEM as i32),
                    _ => -(EINVAL as i32),
                };
            }
        };

        let rtc = (crate::platform::RTC_BASE as usize) & !(crate::page::PAGE_SIZE - 1);
        let uart = (crate::platform::UART0_BASE as usize) & !(crate::page::PAGE_SIZE - 1);

        let result = crate::page::map_page(root, rtc, rtc, crate::page::PTE_KERNEL_RW)
            .and_then(|()| crate::page::map_page(root, uart, uart, crate::page::PTE_KERNEL_RW));
        if let Err(err) = result {
            crate::page::destroy_user_root(root);
            return match err {
                crate::page::Error::OutOfMemory => -(ENOMEM as i32),
                _ => -(EINVAL as i32),
            };
        }

        if !process::register(root) {
            crate::page::destroy_user_root(root);
            return -(ENOMEM as i32);
        }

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

        let slot = match scheduler::spawn_user_task(root, entry as usize, sp as usize, 0) {
            Ok(slot) => slot,
            Err(code) => {
                EXECUTING.store(false, Ordering::SeqCst);
                return code;
            }
        };
        let exit = scheduler::wait_and_reap(slot);
        let result = crate::lab_api::OslabUserResult {
            status: exit.status,
            reason: exit.reason as u64,
        };
        unsafe { out.write(result) };
        EXECUTING.store(false, Ordering::SeqCst);
        0
    }
}
