use crate::lab_api::{OslabVgpuDmaOps as Ops, OslabVgpuLease as Lease};
use crate::{page, runtime::KernelCell};
use core::{ffi::c_void, ptr};

#[derive(Clone, Copy)]
struct Record {
    cookie: usize,
    bytes: u32,
    pinned: bool,
}

const EMPTY: Record = Record {
    cookie: 0,
    bytes: 0,
    pinned: false,
};

struct Registry {
    last_cookie: usize,
    heads: [Record; page::PAGE_COUNT],
}

static DMA: KernelCell<Registry> = KernelCell::new(Registry {
    last_cookie: 0,
    heads: [EMPTY; page::PAGE_COUNT],
});

fn context() -> *mut c_void {
    (&raw const DMA).cast_mut().cast()
}

fn head_index(pa: usize) -> usize {
    (pa - page::POOL_START) / page::PAGE_SIZE
}

unsafe extern "C" fn allocate(
    ctx: *mut c_void,
    bytes: usize,
    alignment: usize,
    out: *mut Lease,
) -> bool {
    if ctx != context() || out.is_null() || !out.is_aligned() {
        return false;
    }
    DMA.with(|registry| {
        let Some(cookie) = registry.last_cookie.checked_add(1) else {
            return false;
        };
        let Some(pa) = page::alloc_dma(bytes, alignment) else {
            return false;
        };
        const _: () = assert!(page::POOL_END - page::POOL_START <= u32::MAX as usize);
        registry.last_cookie = cookie;
        registry.heads[head_index(pa)] = Record {
            cookie,
            bytes: bytes as u32,
            pinned: false,
        };
        unsafe {
            out.write(Lease {
                owner: ctx,
                cookie: ptr::without_provenance_mut(cookie),
                cpu: page::phys_to_virt(pa) as *mut c_void,
                bytes,
                gpa: pa as u64,
            })
        };
        true
    })
}

unsafe fn with_lease(
    ctx: *mut c_void,
    lease: *const Lease,
    work: impl FnOnce(&Lease, &mut Record) -> bool,
) -> bool {
    if ctx != context() || lease.is_null() || !lease.is_aligned() {
        return false;
    }
    let lease = unsafe { &*lease };
    let pa = lease.gpa as usize;
    if lease.owner != ctx || !page::is_pool_page(pa) || lease.cpu.addr() != page::phys_to_virt(pa) {
        return false;
    }
    DMA.with(|registry| {
        let record = &mut registry.heads[head_index(pa)];
        record.cookie != 0
            && record.cookie == lease.cookie.addr()
            && record.bytes as usize == lease.bytes
            && work(lease, record)
    })
}

unsafe extern "C" fn pin(ctx: *mut c_void, lease: *mut Lease) -> bool {
    unsafe {
        with_lease(ctx, lease, |_, record| {
            if record.pinned {
                return false;
            }
            record.pinned = true;
            true
        })
    }
}

unsafe extern "C" fn unpin(ctx: *mut c_void, lease: *mut Lease) {
    unsafe {
        with_lease(ctx, lease, |_, record| {
            record.pinned = false;
            true
        });
    }
}

unsafe extern "C" fn gpa(
    ctx: *mut c_void,
    lease: *const Lease,
    offset: usize,
    bytes: usize,
    out: *mut u64,
) -> bool {
    if out.is_null() || !out.is_aligned() || bytes == 0 {
        return false;
    }
    unsafe {
        with_lease(ctx, lease, |lease, _| {
            if offset >= lease.bytes || bytes > lease.bytes - offset {
                return false;
            }
            out.write(lease.gpa + offset as u64);
            true
        })
    }
}

unsafe extern "C" fn release(ctx: *mut c_void, lease: *mut Lease) -> bool {
    unsafe {
        with_lease(ctx, lease, |lease, record| {
            if record.pinned || !page::free_dma(lease.gpa as usize, lease.bytes) {
                return false;
            }
            *record = EMPTY;
            true
        })
    }
}

unsafe extern "C" fn yield_now(_: *mut c_void) {
    core::hint::spin_loop();
}

static OPS: Ops = Ops {
    allocate,
    pin,
    unpin,
    gpa,
    release,
    yield_now,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn oslab_dma_ops(out_context: *mut *mut c_void) -> *const Ops {
    if out_context.is_null() || !out_context.is_aligned() {
        return ptr::null();
    }
    unsafe { out_context.write(context()) };
    &OPS
}
