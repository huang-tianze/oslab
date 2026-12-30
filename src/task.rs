use crate::runtime::KernelCell;
use crate::static_assert;
use crate::switch::Context;

pub const TASK_SLOTS: usize = 32;
pub const KERNEL_STACK_SIZE: usize = 16 * 1024;

#[repr(C, align(16))]
struct KernelStack([u8; KERNEL_STACK_SIZE]);

static KERNEL_STACKS: [KernelCell<KernelStack>; TASK_SLOTS] =
    [const { KernelCell::new(KernelStack([0; KERNEL_STACK_SIZE])) }; TASK_SLOTS];

static_assert! {
    KERNEL_STACK_SIZE.is_multiple_of(16),
    core::mem::align_of::<KernelStack>() == 16,
}

pub fn kernel_stack_top(slot: usize) -> usize {
    assert!(slot < TASK_SLOTS, "task slot out of range");
    KERNEL_STACKS[slot].with(|stack| {
        let base = stack.0.as_ptr() as usize;
        (base + KERNEL_STACK_SIZE) & !15usize
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WaitReason {
    Sleep { deadline: u64 },
    Stdin { poll_deadline: u64 },
    MessageQueue { queue_id: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Ready,
    Running,
    Exited,
    Blocked(WaitReason),
}

#[derive(Clone, Copy)]
pub struct Task {
    pub id: u64,
    pub root: usize,
    pub context: Context,
    pub state: TaskState,
    pub exit_status: i64,
    pub exit_reason: u32,
    pub owns_process: bool,
    pub auto_reap: bool,
    pub stdin_parent: Option<u64>,
}
