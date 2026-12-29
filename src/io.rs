pub mod uart {
    #![allow(non_upper_case_globals)]

    use crate::platform::UART0_BASE;
    const uart0: usize = UART0_BASE as usize;

    #[allow(clippy::identity_op)]
    const thr: *mut u8 = (uart0 + 0x00) as *mut u8; // Transmitter Holding Register
    #[allow(clippy::identity_op)]
    const rbr: *const u8 = (uart0 + 0x00) as *const u8; // Receiver Buffer Register
    const lsr: *const u8 = (uart0 + 0x05) as *const u8; // Line Status Register

    #[allow(unused)]
    const lcr: usize = uart0 + 0x03; // Line Control Register
    #[allow(unused)]
    const ier: usize = uart0 + 0x01; // Interrupt Enable Register

    const dr: u8 = 1 << 0; // Data Ready
    const thre: u8 = 1 << 5; // Transmitter Holding Register Empty
    const finished: u8 = 1 << 6;

    pub fn putchar(ch: u8) {
        loop {
            if unsafe { core::ptr::read_volatile(lsr) } & thre != 0 {
                break;
            }
        }
        unsafe { core::ptr::write_volatile(thr, ch) }
    }

    pub fn try_getchar(ch: &mut u8) -> bool {
        if unsafe { core::ptr::read_volatile(lsr) } & dr != 0 {
            *ch = unsafe { core::ptr::read_volatile(rbr) };
            true
        } else {
            false
        }
    }

    pub fn flush() {
        loop {
            if unsafe { core::ptr::read_volatile(lsr) } & finished != 0 {
                break;
            }
        }
    }
}

pub use uart::*;

static STDIN_BYTE: crate::runtime::KernelCell<Option<u8>> = crate::runtime::KernelCell::new(None);

pub(crate) fn poll_stdin() -> Option<u8> {
    STDIN_BYTE.with(|pending| {
        if pending.is_none() {
            let mut byte = 0;
            if try_getchar(&mut byte) {
                *pending = Some(byte);
            }
        }
        *pending
    })
}

pub fn read(fd: usize, buf: usize, len: usize) -> Result<usize, i64> {
    use crate::{abi, page, scheduler, task::WaitReason, timer};

    if fd != 0 {
        return Err(-abi::EBADF);
    }
    let generation = scheduler::stdin_generation().ok_or(-abi::EBADF)?;
    if len == 0 {
        return Ok(0);
    }
    if len > i64::MAX as usize {
        return Err(-abi::EOVERFLOW);
    }

    let root = page::current_root();
    loop {
        page::check_user_writable(root, buf, len)?;
        if let Some(byte) = poll_stdin() {
            let rc = unsafe {
                crate::lab_api::oslab_space_copy_out(
                    root as *mut core::ffi::c_void,
                    buf as u64,
                    core::ptr::addr_of!(byte).cast(),
                    1,
                )
            };
            if rc < 0 {
                return Err(rc);
            }
            STDIN_BYTE.with(|pending| *pending = None);
            return Ok(1);
        }

        scheduler::block_current(WaitReason::Stdin {
            poll_deadline: timer::next_stdin_poll(timer::now()),
        });
        if scheduler::stdin_generation() != Some(generation) {
            return Err(-abi::EBADF);
        }
    }
}

pub fn write(root: usize, buf: usize, len: usize) -> i64 {
    const USER_START: usize = 0x1_0000;
    const USER_END: usize = 0x003f_ffff_0000;

    if len > i64::MAX as usize {
        return -crate::abi::EOVERFLOW;
    }
    if len == 0 {
        return 0;
    }
    let Some(end) = buf.checked_add(len) else {
        return -crate::abi::EOVERFLOW;
    };
    if buf < USER_START || end > USER_END {
        return -crate::abi::EFAULT;
    }

    let mut cursor = buf & !(crate::page::PAGE_SIZE - 1);
    while cursor < end {
        let Ok(found) = crate::page::lookup_page(root, cursor) else {
            return -crate::abi::EFAULT;
        };
        if found.flags & crate::page::PTE_U == 0 || found.flags & crate::page::PTE_R == 0 {
            return -crate::abi::EFAULT;
        }
        cursor += crate::page::PAGE_SIZE;
    }

    let mut done = 0usize;
    while done < len {
        let cur = buf + done;
        let page_va = cur & !(crate::page::PAGE_SIZE - 1);
        let page_offset = cur & (crate::page::PAGE_SIZE - 1);
        let Ok(found) = crate::page::lookup_page(root, page_va) else {
            return -crate::abi::EFAULT;
        };
        let page_pa = found.physical & !(crate::page::PAGE_SIZE - 1);
        let kernel_page = crate::page::phys_to_virt(page_pa) as *const u8;
        let chunk = core::cmp::min(crate::page::PAGE_SIZE - page_offset, len - done);
        for index in 0..chunk {
            let byte = unsafe { core::ptr::read_volatile(kernel_page.add(page_offset + index)) };
            putchar(byte);
        }
        done += chunk;
    }
    len as i64
}
