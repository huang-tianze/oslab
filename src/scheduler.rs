use crate::process;
use crate::runtime::KernelCell;
use crate::switch::{Context, switch_context};
use crate::task::{self, TASK_SLOTS, Task, TaskState, WaitReason};
use crate::timer;
use crate::{abi, mq, page};

struct SchedulerState {
    tasks: [Option<Task>; TASK_SLOTS],
    ready: ReadyQueue,
    current: Option<usize>,
    quantum_deadline: Option<u64>,
    stdin_owner: Option<usize>, // 任务槽号，退出时撤销
    stdin_generation: u64,
    runner_context: usize,
    next_id: u64,
}

static SCHEDULER: KernelCell<SchedulerState> = KernelCell::new(SchedulerState {
    tasks: [None; TASK_SLOTS],
    ready: ReadyQueue {
        slots: [0; TASK_SLOTS],
        head: 0,
        len: 0,
    },
    current: None,
    quantum_deadline: None,
    stdin_owner: None,
    stdin_generation: 0,
    runner_context: 0,
    next_id: 1,
});

pub struct ExitInfo {
    pub status: i64,
    pub reason: u32,
}

struct ReadyQueue {
    slots: [usize; TASK_SLOTS],
    head: usize,
    len: usize,
}

impl ReadyQueue {
    fn push_back(&mut self, slot: usize) {
        assert!(self.len < TASK_SLOTS);
        assert!(slot < TASK_SLOTS);

        let tail = (self.head + self.len) % TASK_SLOTS;

        self.slots[tail] = slot;
        self.len += 1;
    }

    fn pop_front(&mut self) -> Option<usize> {
        if self.is_empty() {
            return None;
        }

        let slot = self.slots[self.head];

        self.head = (self.head + 1) % TASK_SLOTS;
        self.len -= 1;

        Some(slot)
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Launch {
    Borrowed,
    Joinable,
    Foreground { parent: u64, queue: u64 },
}

pub(crate) fn add_task(
    root: usize,
    user_entry: usize,
    user_sp: usize,
    user_gp: usize,
    argc: usize,
    launch: Launch, // DELTA: owns_process deduced from launch
) -> Result<u64, i32> {
    let (slot, id) = SCHEDULER.with(|s| {
        let slot = s
            .tasks
            .iter()
            .position(Option::is_none)
            .ok_or(-abi::EAGAIN as i32)?;
        if s.next_id > abi::SPAWN_TASK_ID_MAXIMUM {
            return Err(-abi::EOVERFLOW as i32);
        }
        Ok((slot, s.next_id))
    })?;
    if !process::acquire_task_ref(root) {
        return Err(-abi::EINVAL as i32);
    }
    let kernel_stack_top = task::kernel_stack_top(slot);
    let mut context = Context::zeroed();
    context.init_user(kernel_stack_top, user_entry, user_sp, user_gp, argc);
    let stdin_parent = if let Launch::Foreground { parent, queue } = launch {
        if let Err(code) = mq::reserve_completion(parent, queue, id) {
            process::release_task_ref(root);
            return Err(code as i32);
        }
        Some(parent)
    } else {
        None
    };
    SCHEDULER.with(|s| {
        s.next_id += 1;
        s.tasks[slot] = Some(Task {
            id,
            root,
            context,
            state: TaskState::Ready,
            exit_status: 0,
            exit_reason: 0,
            owns_process: !matches!(launch, Launch::Borrowed),
            auto_reap: stdin_parent.is_some(),
            stdin_parent,
        });
        if stdin_parent.is_some() {
            s.change_stdin_owner(Some(slot));
        }
        s.ready.push_back(slot);
    });
    Ok(id)
}

pub(crate) fn current_id() -> u64 {
    SCHEDULER.with(|s| {
        let idx = s.current.expect("scheduler: no running task");
        s.tasks[idx].as_ref().expect("scheduler: task missing").id
    })
}

pub(crate) fn is_live(id: u64) -> bool {
    task_state(id).is_some_and(|state| state != TaskState::Exited)
}

pub(crate) fn is_ready(id: u64) -> bool {
    task_state(id) == Some(TaskState::Ready)
}

pub fn task_root(id: u64) -> Option<usize> {
    SCHEDULER.with(|s| {
        s.tasks
            .iter()
            .flatten()
            .find(|task| task.id == id)
            .map(|task| task.root)
    })
}

fn task_state(id: u64) -> Option<TaskState> {
    SCHEDULER.with(|s| {
        s.tasks
            .iter()
            .flatten()
            .find(|task| task.id == id)
            .map(|task| task.state)
    })
}

pub fn set_stdin_owner(id: u64) -> i32 {
    let result = SCHEDULER.with(|s| {
        let owner = if id == 0 {
            None
        } else {
            let Some(idx) = s.live_slot(id) else {
                return Err(-(crate::abi::ENOENT as i32));
            };
            Some(idx)
        };
        Ok(s.change_stdin_owner(owner))
    });
    match result {
        Ok(woke_reader) => {
            if woke_reader {
                program_next_timer();
            }
            0
        }
        Err(code) => code,
    }
}

pub(crate) fn cancel_foreground(owner: u64, child: u64) {
    let woke_reader = SCHEDULER.with(|s| {
        let (Some(parent), Some(idx)) = (s.live_slot(owner), s.live_slot(child)) else {
            return false;
        };
        let task = s.tasks[idx].as_mut().unwrap();
        if task.stdin_parent != Some(owner) {
            return false;
        }
        task.stdin_parent = None;
        s.change_stdin_owner(Some(parent))
    });
    if woke_reader {
        program_next_timer();
    }
}

pub fn stdin_generation() -> Option<u64> {
    SCHEDULER.with(|s| {
        let idx = s.current?;
        (s.stdin_owner == Some(idx)).then_some(s.stdin_generation)
    })
}

fn take_ready() -> Option<(usize, usize)> {
    SCHEDULER.with(|s| {
        s.process_waits(timer::now());

        let idx = s.ready.pop_front()?;

        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: ready task missing");

        assert!(task.state == TaskState::Ready);

        task.state = TaskState::Running;
        s.current = Some(idx);

        Some((idx, task.root))
    })
}

fn start_quantum() {
    let deadline = timer::next_quantum();

    SCHEDULER.with(|s| {
        debug_assert!(s.current.is_some());

        s.quantum_deadline = Some(deadline);
    });

    program_next_timer();
}

fn finish_quantum() {
    SCHEDULER.with(|s| {
        debug_assert!(s.current.is_none());

        s.quantum_deadline = None;
    });

    program_next_timer();
}

fn dispatch_task(idx: usize, root: usize, join_target: Option<u64>, caller_root: &mut usize) {
    page::activate(root);
    start_quantum();
    let (runner, task_ctx) = SCHEDULER.with(|s| {
        let task = s.tasks[idx].as_ref().expect("scheduler: task missing");
        (
            s.runner_context as *mut Context,
            &task.context as *const Context,
        )
    });
    unsafe { switch_context(runner, task_ctx) };
    // cancel timer ddl whether the task exited, yielded or reached ddl
    finish_quantum();
    let exited = SCHEDULER.with(|s| {
        let task = s.tasks[idx].as_ref()?;
        (task.auto_reap && task.state == TaskState::Exited && Some(task.id) != join_target)
            .then_some(task.id)
    });
    if let Some(id) = exited {
        if *caller_root == root {
            *caller_root = page::boot_root();
        }
        page::activate(*caller_root);
        reap_task(id).expect("scheduler: missing exited child");
    }
}

pub fn on_timer_interrupt(from_user: bool) {
    let now = timer::now();

    let (deadline, has_peer) = SCHEDULER.with(|s| {
        s.process_waits(now);

        (s.quantum_deadline, !s.ready.is_empty())
    });

    if !from_user {
        program_next_timer();
        return;
    }

    let Some(deadline) = deadline else {
        program_next_timer();
        return;
    };

    if !timer::expired(now, deadline) {
        program_next_timer();
    } else if has_peer {
        yield_current();
    } else {
        start_quantum();
    }
}

fn run_scheduler(target: Option<u64>) -> Result<(), i32> {
    if SCHEDULER.with(|s| s.runner_context != 0) {
        return Err(-(crate::abi::EBUSY as i32));
    }
    if let Some(id) = target {
        match task_state(id) {
            None => return Err(-(crate::abi::ENOENT as i32)),
            Some(TaskState::Exited) => return Ok(()),
            _ => {}
        }
    }

    let mut caller_root = page::current_root();
    let mut kernel_ctx = Context::zeroed();
    let runner_addr = &mut kernel_ctx as *mut Context as usize;
    SCHEDULER.with(|s| {
        s.runner_context = runner_addr;
    });

    let outcome = (|| -> Result<(), i32> {
        loop {
            if let Some(id) = target {
                match task_state(id) {
                    None => return Err(-(crate::abi::ENOENT as i32)),
                    Some(TaskState::Exited) => break,
                    _ => {}
                }
            }
            if let Some((idx, root)) = take_ready() {
                dispatch_task(idx, root, target, &mut caller_root);
                continue;
            }
            // MQ 等待没有时钟期限。就绪队列为空时，只要还有等待者，run 就尚未完成。
            let has_waiters = SCHEDULER.with(|s| {
                s.tasks
                    .iter()
                    .flatten()
                    .any(|task| matches!(task.state, TaskState::Blocked(_)))
            });
            if has_waiters {
                program_next_timer();
                idle_wait();
                continue;
            }

            if target.is_some() {
                return Err(-(crate::abi::EAGAIN as i32));
            }

            break;
        }
        Ok(())
    })();

    SCHEDULER.with(|s| {
        s.current = None;
        s.runner_context = 0;
    });
    page::activate(caller_root);
    crate::isa::fence::fence_i();
    outcome
}

pub fn run_all() -> i32 {
    match run_scheduler(None) {
        Ok(()) => 0,
        Err(code) => code,
    }
}

pub fn wait_for_exit(id: u64) -> Result<(), i32> {
    run_scheduler(Some(id))
}

pub fn reap_task(id: u64) -> Option<ExitInfo> {
    let removed = SCHEDULER.with(|s| {
        let slot = s
            .tasks
            .iter()
            .position(|slot| matches!(slot, Some(task) if task.id == id))?;
        let task = s.tasks[slot]?;
        if task.state != TaskState::Exited {
            return None;
        }
        s.tasks[slot] = None;
        Some(task)
    })?;

    process::release_task_ref(removed.root);
    if removed.owns_process {
        if page::current_root() == removed.root {
            page::activate(page::boot_root());
        }
        page::flush_tlb();
        page::destroy_user_root(removed.root);
        process::remove(removed.root);
    }
    Some(ExitInfo {
        status: removed.exit_status,
        reason: removed.exit_reason,
    })
}

pub fn run_once() -> i32 {
    if SCHEDULER.with(|s| s.runner_context != 0) {
        return -(crate::abi::EBUSY as i32);
    }
    let Some((idx, root)) = take_ready() else {
        return 0;
    };
    let mut caller_root = page::current_root();
    let mut kernel_ctx = Context::zeroed();
    let runner_addr = &mut kernel_ctx as *mut Context as usize;
    SCHEDULER.with(|s| {
        s.runner_context = runner_addr;
    });
    dispatch_task(idx, root, None, &mut caller_root);
    SCHEDULER.with(|s| {
        s.current = None;
        s.runner_context = 0;
    });
    page::activate(caller_root);
    crate::isa::fence::fence_i();
    0
}

pub fn yield_current() {
    let (task_ctx, runner_addr) = SCHEDULER.with(|s| {
        let idx = s
            .current
            .take()
            .expect("scheduler: yield without current task");
        let runner = s.runner_context;
        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: current task missing");
        assert!(task.state == TaskState::Running);
        task.state = TaskState::Ready;
        s.ready.push_back(idx);
        (&mut task.context as *mut Context, runner)
    });
    assert_ne!(runner_addr, 0);
    unsafe { switch_context(task_ctx, runner_addr as *const Context) };
}

pub fn exit_current(status: i64, reason: u32) -> ! {
    let id = current_id();
    mq::destroy_owned_by(id);
    let runner_addr = SCHEDULER.with(|s| {
        let idx = s
            .current
            .take()
            .expect("scheduler: exit without current task");
        if s.stdin_owner == Some(idx) {
            let parent = s.tasks[idx].as_ref().unwrap().stdin_parent;
            s.change_stdin_owner(parent.and_then(|id| s.live_slot(id)));
        }
        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: current task missing");
        task.state = TaskState::Exited;
        task.exit_status = status;
        task.exit_reason = reason;
        s.runner_context
    });
    mq::complete(id, status, reason);
    assert_ne!(runner_addr, 0, "scheduler: missing runner context");
    let mut discarded = Context::zeroed();
    unsafe { switch_context(&mut discarded, runner_addr as *const Context) };
    unreachable!("exited task resumed")
}

pub fn block_current(reason: WaitReason) {
    let (task_ctx, runner_addr) = SCHEDULER.with(|s| {
        let idx = s
            .current
            .take()
            .expect("scheduler: block without current task");

        let runner = s.runner_context;

        let task = s.tasks[idx]
            .as_mut()
            .expect("scheduler: current task missing");

        assert!(task.state == TaskState::Running);

        task.state = TaskState::Blocked(reason);

        (&mut task.context as *mut Context, runner)
    });

    assert_ne!(runner_addr, 0);

    unsafe { switch_context(task_ctx, runner_addr as *const Context) };
}

pub(crate) enum Wake {
    One,
    All,
}

// 等待关系只存在任务状态中。转成 Ready 后，下一次发送就不会再选中它。
pub(crate) fn wake_mq_receivers(queue_id: u64, mode: Wake) {
    let waiting = TaskState::Blocked(WaitReason::MessageQueue { queue_id });
    SCHEDULER.with(|s| {
        for idx in 0..TASK_SLOTS {
            if s.tasks[idx]
                .as_ref()
                .is_some_and(|task| task.state == waiting)
            {
                s.wake_task(idx);
                if matches!(mode, Wake::One) {
                    break;
                }
            }
        }
    });
}

impl SchedulerState {
    fn live_slot(&self, id: u64) -> Option<usize> {
        self.tasks.iter().position(|slot| {
            slot.as_ref()
                .is_some_and(|task| task.id == id && task.state != TaskState::Exited)
        })
    }

    // 输入权唯一，轮询期限随 Blocked 状态一起撤销。
    fn stdin_wait(&self) -> Option<(usize, u64)> {
        let idx = self.stdin_owner?;
        match self.tasks[idx].as_ref()?.state {
            TaskState::Blocked(WaitReason::Stdin { poll_deadline }) => Some((idx, poll_deadline)),
            _ => None,
        }
    }

    fn change_stdin_owner(&mut self, owner: Option<usize>) -> bool {
        if self.stdin_owner == owner {
            return false;
        }
        let waiting = self.stdin_wait();
        self.stdin_generation = self.stdin_generation.wrapping_add(1);
        self.stdin_owner = owner;
        if let Some((idx, _)) = waiting {
            self.wake_task(idx);
        }
        waiting.is_some()
    }

    fn process_waits(&mut self, now: u64) {
        self.wake_expired_sleepers(now);
        let Some((idx, deadline)) = self.stdin_wait() else {
            return;
        };
        if !timer::expired(now, deadline) {
            return;
        }
        if crate::io::poll_stdin().is_some() {
            self.wake_task(idx);
        } else {
            // 只有真正检查过 UART 才续约，其他任务 yield 不会推迟轮询。
            let task = self.tasks[idx].as_mut().expect("scheduler: reader missing");
            task.state = TaskState::Blocked(WaitReason::Stdin {
                poll_deadline: timer::next_stdin_poll(now),
            });
        }
    }

    fn wake_task(&mut self, idx: usize) {
        let task = self.tasks[idx].as_mut().expect("scheduler: task missing");

        assert!(matches!(task.state, TaskState::Blocked(_)));

        task.state = TaskState::Ready;

        self.ready.push_back(idx);
    }

    fn wake_expired_sleepers(&mut self, now: u64) {
        loop {
            let next = self
                .tasks
                .iter()
                .enumerate()
                .filter_map(|(idx, slot)| {
                    let task = slot.as_ref()?;

                    let TaskState::Blocked(WaitReason::Sleep { deadline }) = task.state else {
                        return None;
                    };

                    if !timer::expired(now, deadline) {
                        return None;
                    }

                    let overdue = now.wrapping_sub(deadline);

                    Some((idx, overdue, task.id))
                })
                .min_by_key(|&(_, overdue, id)| (core::cmp::Reverse(overdue), id));

            let Some((idx, _, _)) = next else {
                break;
            };

            self.wake_task(idx);
        }
    }

    fn next_wait_deadline(&self) -> Option<u64> {
        self.tasks
            .iter()
            .flatten()
            .filter_map(|task| match task.state {
                TaskState::Blocked(WaitReason::Sleep { deadline }) => Some(deadline),
                TaskState::Blocked(WaitReason::Stdin { poll_deadline }) => Some(poll_deadline),
                _ => None,
            })
            .min()
    }
}

fn program_next_timer() {
    let next = SCHEDULER.with(|s| {
        s.quantum_deadline
            .into_iter()
            .chain(s.next_wait_deadline())
            .min()
    });

    match next {
        Some(deadline) => timer::set_timer(deadline),
        None => timer::cancel(),
    }
}

fn idle_wait() {
    unsafe {
        core::arch::asm!("wfi", "csrsi sstatus, 2", "csrci sstatus, 2",);
    }
}
