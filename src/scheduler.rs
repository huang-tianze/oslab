use crate::page;
use crate::process;
use crate::runtime::KernelCell;
use crate::switch::{Context, switch_context};
use crate::task::{self, TASK_SLOTS, Task, TaskState};

struct SchedulerState {
    tasks: [Option<Task>; TASK_SLOTS],
    current: Option<usize>,
    runner_context: usize,
    cursor: usize,
}

static SCHEDULER: KernelCell<SchedulerState> = KernelCell::new(SchedulerState {
    tasks: [None; TASK_SLOTS],
    current: None,
    runner_context: 0,
    cursor: 0,
});

pub struct ExitInfo {
    pub status: i64,
    pub reason: u32,
}

pub fn spawn_user_task(
    root: usize,
    user_entry: usize,
    user_sp: usize,
    user_gp: usize,
) -> Result<usize, i32> {
    let Some(slot) = SCHEDULER.with(|s| s.tasks.iter().position(|slot| slot.is_none())) else {
        return Err(-(crate::abi::ENOMEM as i32));
    };
    if !process::acquire_task(root) {
        return Err(-(crate::abi::EINVAL as i32));
    }
    let kernel_stack_top = task::kernel_stack_top(slot);
    let mut context = Context::zeroed();
    context.init_user(kernel_stack_top, user_entry, user_sp, user_gp);
    let stored = SCHEDULER.with(|s| {
        if s.tasks[slot].is_some() {
            return false;
        }
        s.tasks[slot] = Some(Task {
            root,
            context,
            state: TaskState::Ready,
            exit_status: 0,
            exit_reason: 0,
        });
        true
    });
    if !stored {
        process::release_task(root);
        return Err(-(crate::abi::ENOMEM as i32));
    }
    Ok(slot)
}

pub fn wait_and_reap(slot: usize) -> ExitInfo {
    let caller_root = page::current_root();
    let mut kernel_ctx = Context::zeroed();
    let runner_addr = &mut kernel_ctx as *mut Context as usize;
    SCHEDULER.with(|s| {
        s.runner_context = runner_addr;
    });

    loop {
        let done = SCHEDULER
            .with(|s| matches!(s.tasks[slot], Some(task) if task.state == TaskState::Exited));
        if done {
            break;
        }

        let next = SCHEDULER.with(|s| -> Option<(usize, usize)> {
            for step in 0..TASK_SLOTS {
                let idx = (s.cursor + step) % TASK_SLOTS;
                let ready_root = match s.tasks[idx].as_mut() {
                    Some(task) if task.state == TaskState::Ready => {
                        task.state = TaskState::Running;
                        Some(task.root)
                    }
                    _ => None,
                };
                if let Some(root) = ready_root {
                    s.current = Some(idx);
                    s.cursor = (idx + 1) % TASK_SLOTS;
                    return Some((idx, root));
                }
            }
            None
        });
        let Some((idx, root)) = next else {
            panic!("scheduler: no runnable task");
        };

        let context_ptr = SCHEDULER.with(|s| {
            &s.tasks[idx]
                .as_ref()
                .expect("scheduler: task missing")
                .context as *const Context
        });
        page::activate(root);
        unsafe { switch_context(&mut kernel_ctx, context_ptr) };

        SCHEDULER.with(|s| {
            if let Some(current) = s.current
                && s.tasks[current].is_some_and(|task| task.state == TaskState::Exited)
            {
                s.current = None;
            }
        });
    }

    SCHEDULER.with(|s| {
        s.current = None;
        s.runner_context = 0;
    });
    page::activate(caller_root);
    crate::isa::fence::fence_i();

    let (root, status, reason) = SCHEDULER
        .with(|s| {
            let task = s.tasks[slot].take()?;
            Some((task.root, task.exit_status, task.exit_reason))
        })
        .expect("scheduler: exited task missing");
    process::release_task(root);
    ExitInfo { status, reason }
}

pub fn exit_current(status: i64, reason: u32) -> ! {
    let (task_ctx, runner_addr) = SCHEDULER.with(|s| {
        let idx = s.current.expect("scheduler: exit without current task");
        let runner = s.runner_context;
        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: current task missing");
        task.state = TaskState::Exited;
        task.exit_status = status;
        task.exit_reason = reason;
        (&mut task.context as *mut Context, runner)
    });
    assert_ne!(runner_addr, 0, "scheduler: missing runner context");
    unsafe { switch_context(task_ctx, runner_addr as *const Context) };
    unreachable!("exited task resumed")
}
