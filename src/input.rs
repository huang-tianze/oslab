use crate::{abi, devices, kernel_hal::KernelHal, lab_api, page, runtime::KernelCell};
use oslab_virtio_input::{EventRecord, InputAdapter, KEYBOARD_SOURCE, MAX_READ_RECORDS};
use virtio_drivers::{device::input::VirtIOInput, transport::mmio::MmioTransport};

type Keyboard = InputAdapter<KernelHal, MmioTransport<'static>>;
static KEYBOARD: KernelCell<Option<Keyboard>> = KernelCell::new(None);
const EVENT_BYTES: usize = 16;

pub(crate) fn init() -> Result<(), i64> {
    KEYBOARD.with(|slot| {
        if slot.is_some() {
            return Ok(());
        }
        for base in devices::inputs() {
            let transport = unsafe { MmioTransport::new(base.cast(), page::PAGE_SIZE) }
                .map_err(|_| -abi::EIO)?;
            let device = VirtIOInput::<KernelHal, _>::new(transport).map_err(|_| -abi::EIO)?;
            if let Ok(keyboard) = InputAdapter::attach(device, KEYBOARD_SOURCE) {
                *slot = Some(keyboard);
                return Ok(());
            }
        }
        Err(-abi::ENODEV)
    })
}

pub(crate) fn sys_input_read(addr: usize, capacity: usize, flags: usize) -> i64 {
    let Some(bytes) = capacity.checked_mul(EVENT_BYTES) else {
        return -abi::EOVERFLOW;
    };
    if !(1..=MAX_READ_RECORDS).contains(&capacity) || flags != 0 {
        return -abi::EINVAL;
    }

    KEYBOARD.with(|slot| {
        let Some(keyboard) = slot else {
            return -abi::ENODEV;
        };
        keyboard.ack_interrupt();
        keyboard.poll();
        let mut events = [EventRecord::default(); MAX_READ_RECORDS];
        let count = match keyboard.peek(&mut events[..capacity]) {
            Ok(0) => return 0,
            Ok(n) => n,
            Err(_) => return -abi::EIO,
        };

        let root = page::current_root();
        if let Err(rc) = page::check_user_writable(root, addr, bytes) {
            return rc;
        }
        let mut encoded = [[0u8; EVENT_BYTES]; MAX_READ_RECORDS];
        for (event, out) in events[..count].iter().zip(&mut encoded) {
            event.encode_le(out);
        }
        let used = (count * EVENT_BYTES) as u64;
        let copied = unsafe {
            lab_api::oslab_space_copy_out(
                root as *mut _,
                addr as u64,
                encoded.as_ptr().cast(),
                used,
            )
        };
        if copied < 0 {
            return copied;
        }
        if copied as u64 != used || keyboard.commit(count).is_err() {
            return -abi::EIO;
        }
        count as i64
    })
}
