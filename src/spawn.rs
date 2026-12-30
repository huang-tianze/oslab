//! 从父任务复制参数，按 MiniFS 文件名启动前台程序。

use crate::scheduler::Launch;
use crate::{abi, elf, fs, lab_api, mq, oslab_wrapper, page, process, scheduler};

const MAX_ARGS: usize = abi::SPAWN_MAXIMUM_ARGC_INCLUDING_ARGV0 as usize;
const MAX_BYTES: usize = abi::SPAWN_MAXIMUM_AGGREGATE_ARGUMENT_BYTES_INCLUDING_NULS as usize;

const _: () = assert!(
    (MAX_BYTES + (MAX_ARGS + 3) * 8).next_multiple_of(16)
        <= abi::SPAWN_MAXIMUM_INITIAL_FRAME_BYTES as usize
);

fn map_elf_error(err: elf::Error) -> i32 {
    match err {
        elf::Error::InvalidElf => -abi::ENOEXEC as i32,
        elf::Error::OutOfMemory => -abi::ENOMEM as i32,
        elf::Error::StackWrite => -abi::EFAULT as i32,
        elf::Error::InvalidArgs => -abi::EINVAL as i32,
    }
}

/// DELTA: add `launch` param for `add_task`
pub(crate) fn create_task(image: &[u8], args: &[&str], launch: Launch) -> Result<u64, i32> {
    let parsed = elf::parse_elf(image).map_err(map_elf_error)?;
    let root = oslab_wrapper::create_space_root()?;
    let result = (|| {
        let loaded = elf::load_elf(root, &parsed, args).map_err(map_elf_error)?;
        let rc = process::init_brk(root, loaded.heap_start);
        if rc != 0 {
            return Err(rc);
        }
        scheduler::add_task(root, loaded.entry, loaded.sp, 0, loaded.argc, launch)
    })();
    if result.is_err() {
        page::flush_tlb();
        page::destroy_user_root(root);
        process::remove(root);
    }
    result
}

pub(crate) fn from_file(args: &[&str], launch: Launch) -> Result<u64, i32> {
    let name = args.first().ok_or(-abi::EINVAL as i32)?;
    let mut file = core::ptr::null();
    let mut len = 0;

    let image = unsafe {
        let rc = fs::lookup(name.as_ptr(), name.len() as u64, &mut file, &mut len);
        if rc != 0 {
            return Err(rc);
        }
        core::slice::from_raw_parts(file, len as usize)
    };
    create_task(image, args, launch)
}

#[inline(never)]
pub(crate) fn sys_spawn(
    name_addr: u64,
    name_len: u64,
    table_addr: u64,
    argc: usize,
    queue: u64,
) -> Result<u64, i64> {
    if argc == 0 || (argc == 1 && table_addr != 0) {
        return Err(-abi::EINVAL);
    }
    if argc > MAX_ARGS {
        return Err(-abi::E2BIG);
    }
    let root = page::current_root();
    let name = fs::read_user_name(root, name_addr, name_len)?;
    let mut args = [""; MAX_ARGS];
    args[0] = core::str::from_utf8(&name[..name_len as usize]).map_err(|_| -abi::EINVAL)?;

    let mut descriptors = [abi::oslab_spawn_arg::default(); MAX_ARGS - 1];
    let extra = &mut descriptors[..argc - 1];
    if !extra.is_empty() {
        let bytes = core::mem::size_of_val(extra);
        let rc = unsafe {
            lab_api::oslab_space_copy_in(
                root as *mut _,
                extra.as_mut_ptr().cast(),
                table_addr,
                bytes as u64,
            )
        };
        if rc < 0 {
            return Err(rc);
        }
        if !table_addr.is_multiple_of(core::mem::align_of::<abi::oslab_spawn_arg>() as u64) {
            return Err(-abi::EINVAL);
        }
    }

    let mut storage = [0u8; MAX_BYTES];
    let mut remaining = &mut storage[name_len as usize + 1..];
    for (arg, desc) in args[1..argc].iter_mut().zip(extra) {
        if desc.reserved_zero != 0 {
            return Err(-abi::EINVAL);
        }
        if desc.length > abi::SPAWN_MAXIMUM_ARGUMENT_BYTES_EXCLUDING_NUL {
            return Err(-abi::ENAMETOOLONG);
        }
        let len = desc.length as usize;
        let (slot, rest) = remaining.split_at_mut_checked(len + 1).ok_or(-abi::E2BIG)?;
        remaining = rest;
        if len == 0 {
            continue;
        }
        let rc = unsafe {
            lab_api::oslab_space_copy_in(
                root as *mut _,
                slot.as_mut_ptr().cast(),
                desc.bytes,
                len as u64,
            )
        };
        if rc < 0 {
            return Err(rc);
        }
        if slot[..len].contains(&0) {
            return Err(-abi::EINVAL);
        }
        *arg = core::str::from_utf8(&slot[..len]).map_err(|_| -abi::EINVAL)?;
    }

    let parent = scheduler::current_id();
    mq::check_completion(parent, queue)?;
    if scheduler::stdin_generation().is_none() {
        return Err(-abi::EBUSY);
    }
    from_file(&args[..argc], Launch::Foreground { parent, queue }).map_err(|code| {
        if code == -abi::EAGAIN as i32 {
            -abi::ENOMEM
        } else {
            i64::from(code)
        }
    })
}
