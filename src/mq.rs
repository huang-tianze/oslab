use crate::abi::{self, oslab_mq_message as Message, oslab_mq_record as Record};
use crate::{lab_api, page, runtime::KernelCell, scheduler, task::WaitReason};
use core::mem::size_of;

const SLOTS: usize = abi::MQ_QUEUE_SLOTS as usize;
const CAPACITY: usize = abi::MQ_RECORDS_PER_QUEUE as usize;
const EMPTY_RECORD: Record = Record {
    kind: 0,
    payload_length: 0,
    source_task_id: 0,
    completion_status: 0,
    completion_reason: 0,
    reserved_zero: 0,
    payload: [0; abi::MQ_PAYLOAD_BYTES as usize],
};

struct Slot {
    generation: u32,
    owner: Option<u64>,
    records: [Record; CAPACITY],
    head: usize,
    len: usize,
}

static QUEUES: KernelCell<[Slot; SLOTS]> = KernelCell::new(
    [const {
        Slot {
            generation: 0,
            owner: None,
            records: [EMPTY_RECORD; CAPACITY],
            head: 0,
            len: 0,
        }
    }; SLOTS],
);

impl Slot {
    fn id(&self, index: usize) -> u64 {
        (u64::from(self.generation) << abi::MQ_QUEUE_SLOT_BITS) | index as u64
    }

    fn remove(&mut self, id: u64) {
        self.owner = None;
        self.head = 0;
        self.len = 0;
        scheduler::wake_mq_receivers(id, scheduler::Wake::All);
    }

    fn push(&mut self, source: u64, message: Message) -> Result<(), i64> {
        let len = message.payload_length as usize;
        if message.requested_kind != 0
            || len > message.payload.len()
            || message.payload[len..].iter().any(|&b| b != 0)
        {
            return Err(-abi::EINVAL);
        }
        if self.len == CAPACITY {
            return Err(-abi::EAGAIN);
        }
        let tail = (self.head + self.len) % CAPACITY;
        self.records[tail] = Record {
            kind: abi::MQ_RECORD_KIND_ORDINARY,
            source_task_id: source,
            payload_length: message.payload_length,
            payload: message.payload,
            ..EMPTY_RECORD
        };
        self.len += 1;
        Ok(())
    }
}

fn lookup(slots: &mut [Slot; SLOTS], id: u64) -> Result<&mut Slot, i64> {
    let index = id as u32 as usize;
    let generation = (id >> abi::MQ_QUEUE_SLOT_BITS) as u32;
    if index >= SLOTS
        || !(abi::MQ_QUEUE_GENERATION_MIN..=abi::MQ_QUEUE_GENERATION_MAX).contains(&generation)
    {
        return Err(-abi::EINVAL);
    }
    let slot = &mut slots[index];
    if slot.owner.is_none() || slot.generation != generation {
        return Err(-abi::EIDRM);
    }
    Ok(slot)
}

pub(crate) fn create(owner: u64) -> Result<u64, i64> {
    QUEUES.with(|slots| {
        let (index, slot) = slots
            .iter_mut()
            .enumerate()
            .find(|(_, s)| s.owner.is_none() && s.generation < abi::MQ_QUEUE_GENERATION_MAX)
            .ok_or(-abi::ENOSPC)?;
        slot.generation += 1;
        slot.owner = Some(owner);
        Ok(slot.id(index))
    })
}

pub(crate) fn destroy(owner: u64, id: u64) -> Result<(), i64> {
    QUEUES.with(|slots| {
        let slot = lookup(slots, id)?;
        if slot.owner != Some(owner) {
            return Err(-abi::EPERM);
        }
        slot.remove(id);
        Ok(())
    })
}

pub(crate) fn destroy_owned_by(owner: u64) {
    QUEUES.with(|slots| {
        for (index, slot) in slots.iter_mut().enumerate() {
            if slot.owner == Some(owner) {
                slot.remove(slot.id(index));
            }
        }
    });
}

pub(crate) enum Input<'a> {
    Kernel(&'a Message),
    User(usize),
}

fn read_user_message(addr: usize) -> Result<Message, i64> {
    let mut message = Message {
        requested_kind: 0,
        payload_length: 0,
        payload: [0; abi::MQ_PAYLOAD_BYTES as usize],
    };
    let rc = unsafe {
        lab_api::oslab_space_copy_in(
            page::current_root() as *mut _,
            core::ptr::addr_of_mut!(message).cast(),
            addr as u64,
            size_of::<Message>() as u64,
        )
    };
    if rc < 0 {
        return Err(rc);
    }
    Ok(message)
}

pub(crate) fn send(source: u64, id: u64, input: Input<'_>) -> Result<(), i64> {
    QUEUES.with(|slots| {
        let slot = lookup(slots, id)?;
        let message = match input {
            Input::Kernel(message) => *message,
            Input::User(addr) => read_user_message(addr)?,
        };
        slot.push(source, message)
    })?;
    scheduler::wake_mq_receivers(id, scheduler::Wake::One);
    Ok(())
}

pub(crate) fn recv(id: u64, addr: usize) -> Result<(), i64> {
    loop {
        let received = QUEUES.with(|slots| -> Result<bool, i64> {
            let slot = lookup(slots, id)?;
            let root = page::current_root();
            let bytes = size_of::<Record>();
            if slot.len == 0 {
                page::check_user_writable(root, addr, bytes)?;
                return Ok(false);
            }
            let rc = unsafe {
                lab_api::oslab_space_copy_out(
                    root as *mut _,
                    addr as u64,
                    core::ptr::addr_of!(slot.records[slot.head]).cast(),
                    bytes as u64,
                )
            };
            if rc < 0 {
                return Err(rc);
            }
            slot.head = (slot.head + 1) % CAPACITY;
            slot.len -= 1;
            Ok(true)
        })?;
        if received {
            return Ok(());
        }
        scheduler::block_current(WaitReason::MessageQueue { queue_id: id });
    }
}
