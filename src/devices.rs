use crate::{console, page, runtime::KernelCell};
use core::ptr::NonNull;

const MAGIC: u32 = 0x7472_6976;
const GPU: u32 = 16;
const INPUT: u32 = 18;

static IDS: KernelCell<[u32; page::VIRTIO_SLOTS]> = KernelCell::new([0; page::VIRTIO_SLOTS]);

fn window(index: usize) -> *mut u32 {
    (page::VIRTIO_BASE + index * page::PAGE_SIZE) as *mut u32
}

pub(crate) fn probe(trace: bool) {
    IDS.with(|ids| {
        for (index, id) in ids.iter_mut().enumerate() {
            let r = window(index);
            let (magic, version, device) = unsafe {
                (
                    r.read_volatile(),
                    r.wrapping_add(1).read_volatile(),
                    r.wrapping_add(2).read_volatile(),
                )
            };
            *id = if magic == MAGIC && version == 2 {
                device
            } else {
                0
            };
            if trace {
                let _ = console::oslab_println!(
                    "slot={} magic={:x} version={} id={}",
                    index,
                    magic,
                    version,
                    device
                );
            }
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn oslab_gpu_mmio() -> *mut u32 {
    IDS.with(|ids| ids.iter().position(|&id| id == GPU))
        .map_or(core::ptr::null_mut(), window)
}

pub(crate) fn inputs() -> impl Iterator<Item = NonNull<u8>> {
    IDS.with(|ids| *ids)
        .into_iter()
        .enumerate()
        .filter(|&(_, id)| id == INPUT)
        .filter_map(|(index, _)| NonNull::new(window(index).cast()))
}
