//! Process group and execution lifecycle guards for external tools.
//!
//! Provides RAII guards to ensure all descendant processes in a spawned tree
//! (Unix process groups via `process_group(0)` + `killpg(SIGKILL)` and Windows
//! Job Objects configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` +
//! `TerminateJobObject`) are terminated on future drop, timeout, or cancellation,
//! preventing orphaned background processes from lingering after cancellation.
//! Also provides bounded output drains to prevent unbounded memory consumption
//! when commands produce high volumes of stdout/stderr.

use std::time::Duration;

/// Default maximum bytes captured per stream (`stdout` / `stderr`) by
/// [`output_in_process_group`], [`GroupedOutputExt::output_grouped`], and
/// [`std_output_retry_etxtbsy`] (16 MiB) so a runaway subprocess (`yes`,
/// infinite log stream) cannot OOM the host process.
pub const MAX_GROUPED_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[cfg(windows)]
mod win_job {
    use std::collections::{HashSet, VecDeque};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Weak};

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    impl FileTime {
        #[inline]
        const fn is_non_zero(self) -> bool {
            (self.low | self.high) != 0
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(job_attributes: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            info_class: i32,
            info: *const c_void,
            info_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation_time: *mut FileTime,
            exit_time: *mut FileTime,
            kernel_time: *mut FileTime,
            user_time: *mut FileTime,
        ) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, th32_process_id: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(object: *mut c_void) -> i32;
    }

    pub(crate) struct WindowsJobInner {
        handle: *mut c_void,
        disarmed: AtomicBool,
    }

    // SAFETY: Win32 Job Object handles are kernel-synchronized OS handles safe
    // to transfer and invoke (`TerminateJobObject`, `SetInformationJobObject`,
    // `CloseHandle`) across threads.
    unsafe impl Send for WindowsJobInner {}
    // SAFETY: See `Send` note above; `disarmed` is atomic and Win32 job handle
    // syscalls are thread-safe in the Windows kernel.
    unsafe impl Sync for WindowsJobInner {}

    impl Drop for WindowsJobInner {
        fn drop(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                if !self.disarmed.load(Ordering::Acquire) {
                    // Best-effort explicit termination in addition to the kernel's
                    // `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` teardown when `CloseHandle`
                    // releases the final handle reference below.
                    unsafe {
                        let _ = TerminateJobObject(self.handle, 1);
                    }
                }
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
            }
        }
    }

    #[derive(Clone)]
    pub(crate) struct WindowsJob(Arc<WindowsJobInner>);

    #[derive(Clone)]
    pub(crate) struct WindowsJobWeak(Weak<WindowsJobInner>);

    impl WindowsJobWeak {
        pub(crate) fn terminate(&self) {
            if let Some(inner) = self.0.upgrade() {
                if !inner.disarmed.load(Ordering::Acquire) {
                    unsafe {
                        let _ = TerminateJobObject(inner.handle, 1);
                    }
                }
            }
        }
    }

    fn set_job_limit_flags(job_handle: *mut c_void, limit_flags: u32) -> bool {
        // SAFETY: `JobObjectExtendedLimitInformation` is a plain `#[repr(C)]` POD
        // struct where all-zero bits represent valid empty Win32 limit counters.
        let mut ext: JobObjectExtendedLimitInformation = unsafe { std::mem::zeroed() };
        ext.basic_limit_information.limit_flags = limit_flags;
        let rc = unsafe {
            SetInformationJobObject(
                job_handle,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&ext as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            )
        };
        rc != 0
    }

    fn create_kill_on_close_job() -> Option<*mut c_void> {
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() || job == INVALID_HANDLE_VALUE {
            return None;
        }
        if !set_job_limit_flags(job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) {
            unsafe {
                let _ = CloseHandle(job);
            }
            return None;
        }
        Some(job)
    }

    /// Assign any pre-existing descendant tree rooted at `root_pid` into `job_handle`.
    /// This closes the microsecond preemption window if a spawned child managed to
    /// create a grandchild before `AssignProcessToJobObject` ran on the root child.
    fn assign_existing_descendants(job_handle: *mut c_void, root_pid: u32) -> usize {
        if root_pid == 0 {
            return 0;
        }
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return 0;
        }

        let mut edges: Vec<(u32, u32)> = Vec::new();
        // SAFETY: `ProcessEntry32W` is `#[repr(C)]` POD; `dw_size` is initialized
        // before calling `Process32FirstW`.
        let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;

        if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
            loop {
                if entry.th32_process_id != 0 {
                    edges.push((entry.th32_parent_process_id, entry.th32_process_id));
                }
                if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                    break;
                }
            }
        }
        unsafe {
            let _ = CloseHandle(snapshot);
        }

        let mut visited: HashSet<u32> = HashSet::new();
        visited.insert(root_pid);
        let mut queue: VecDeque<u32> = VecDeque::new();
        queue.push_back(root_pid);
        let mut assigned_count = 0usize;

        while let Some(parent) = queue.pop_front() {
            for &(ppid, cpid) in &edges {
                if ppid == parent && visited.insert(cpid) {
                    queue.push_back(cpid);
                    let proc_handle =
                        unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, cpid) };
                    if !proc_handle.is_null() && proc_handle != INVALID_HANDLE_VALUE {
                        if unsafe { AssignProcessToJobObject(job_handle, proc_handle) } != 0 {
                            assigned_count += 1;
                        }
                        unsafe {
                            let _ = CloseHandle(proc_handle);
                        }
                    }
                }
            }
        }
        assigned_count
    }

    fn process_may_have_executed(process_handle: *mut c_void) -> bool {
        let mut creation = FileTime::default();
        let mut exit = FileTime::default();
        let mut kernel = FileTime::default();
        let mut user = FileTime::default();
        let ok = unsafe {
            GetProcessTimes(
                process_handle,
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        };
        ok == 0 || exit.is_non_zero() || kernel.is_non_zero() || user.is_non_zero()
    }

    impl WindowsJob {
        pub(crate) fn from_raw_handle(
            process_handle: *mut c_void,
            root_pid: Option<u32>,
        ) -> Option<Self> {
            if process_handle.is_null() || process_handle == INVALID_HANDLE_VALUE {
                return root_pid.and_then(Self::from_pid);
            }
            let job = create_kill_on_close_job()?;
            let assigned = unsafe { AssignProcessToJobObject(job, process_handle) } != 0;
            let mut swept = 0usize;
            if (!assigned || process_may_have_executed(process_handle))
                && root_pid.is_some_and(|p| p != 0)
            {
                swept = assign_existing_descendants(job, root_pid.unwrap_or(0));
            }
            if !assigned && swept == 0 {
                unsafe {
                    let _ = CloseHandle(job);
                }
                return None;
            }
            Some(Self(Arc::new(WindowsJobInner {
                handle: job,
                disarmed: AtomicBool::new(false),
            })))
        }

        pub(crate) fn from_pid(pid: u32) -> Option<Self> {
            if pid == 0 {
                return None;
            }
            let mut proc_handle = unsafe {
                OpenProcess(
                    PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    pid,
                )
            };
            if proc_handle.is_null() || proc_handle == INVALID_HANDLE_VALUE {
                proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
            }
            let job = create_kill_on_close_job()?;
            let mut assigned = false;
            let mut need_sweep = true;
            if !proc_handle.is_null() && proc_handle != INVALID_HANDLE_VALUE {
                assigned = unsafe { AssignProcessToJobObject(job, proc_handle) } != 0;
                need_sweep = !assigned || process_may_have_executed(proc_handle);
                unsafe {
                    let _ = CloseHandle(proc_handle);
                }
            }
            let swept = if need_sweep {
                assign_existing_descendants(job, pid)
            } else {
                0
            };
            if !assigned && swept == 0 {
                unsafe {
                    let _ = CloseHandle(job);
                }
                return None;
            }
            Some(Self(Arc::new(WindowsJobInner {
                handle: job,
                disarmed: AtomicBool::new(false),
            })))
        }

        pub(crate) fn downgrade(&self) -> WindowsJobWeak {
            WindowsJobWeak(Arc::downgrade(&self.0))
        }

        pub(crate) fn terminate(&self) {
            unsafe {
                let _ = TerminateJobObject(self.0.handle, 1);
            }
        }

        pub(crate) fn disarm(&self) {
            self.0.disarmed.store(true, Ordering::Release);
            let _ = set_job_limit_flags(self.0.handle, 0);
        }
    }
}

/// An RAII guard that manages the process group / Windows Job Object of a spawned child process.
///
/// - **Unix**: When spawned in its own process group (`cmd.process_group(0)`), the child's
///   PID is the process group ID (PGID). If the outer future is dropped (cancellation,
///   agent-level step timeout, panic), this guard drops while still armed and sends
///   `SIGKILL` to the entire process group.
/// - **Windows**: Attaches the spawned process (and any descendants) to an anonymous
///   Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Dropping
///   an armed guard or calling [`ProcessGroupGuard::kill`] invokes `TerminateJobObject`
///   and closes the job handle, terminating the entire descendant tree (and if the parent
///   `selfware` process crashes abruptly, the Windows kernel closes the job handle and
///   kills the descendant tree automatically).
///
/// On normal completion, the caller must call [`ProcessGroupGuard::disarm`].
pub struct ProcessGroupGuard {
    pgid: Option<u32>,
    #[cfg(windows)]
    win_job: Option<win_job::WindowsJob>,
    armed: bool,
}

/// Convert a spawned child PID/PGID into a safe `nix::unistd::Pid` for `killpg`,
/// rejecting `0` (caller's own process group), `1` (`init` / launchd), and any
/// `u32` that overflows positive `i32` (`raw <= 1`).
#[cfg(unix)]
#[inline]
pub(crate) fn valid_child_pgid(pgid: u32) -> Option<nix::unistd::Pid> {
    i32::try_from(pgid)
        .ok()
        .filter(|&raw| raw > 1)
        .map(nix::unistd::Pid::from_raw)
}

impl ProcessGroupGuard {
    pub fn new(pgid: Option<u32>) -> Self {
        Self {
            pgid,
            #[cfg(windows)]
            win_job: pgid.and_then(win_job::WindowsJob::from_pid),
            armed: true,
        }
    }

    /// Construct a [`ProcessGroupGuard`] directly from a freshly spawned
    /// [`tokio::process::Child`], binding its raw OS process handle to a
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object on Windows without a PID
    /// lookup race.
    pub fn from_tokio_child(child: &tokio::process::Child) -> Self {
        let pgid = child.id();
        #[cfg(windows)]
        let win_job = match child.raw_handle() {
            Some(raw) => win_job::WindowsJob::from_raw_handle(raw, pgid),
            None => pgid.and_then(win_job::WindowsJob::from_pid),
        };
        Self {
            pgid,
            #[cfg(windows)]
            win_job,
            armed: true,
        }
    }

    /// Construct a [`ProcessGroupGuard`] directly from a freshly spawned
    /// [`std::process::Child`], binding its raw OS process handle to a
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object on Windows without a PID
    /// lookup race.
    pub fn from_std_child(child: &std::process::Child) -> Self {
        let pgid = Some(child.id());
        #[cfg(windows)]
        let win_job = {
            use std::os::windows::io::AsRawHandle;
            win_job::WindowsJob::from_raw_handle(child.as_raw_handle(), pgid)
        };
        Self {
            pgid,
            #[cfg(windows)]
            win_job,
            armed: true,
        }
    }

    /// Disarm the guard when the process and its drains have completed cleanly.
    pub fn disarm(&mut self) {
        self.armed = false;
        #[cfg(windows)]
        if let Some(job) = self.win_job.take() {
            job.disarm();
        }
    }

    /// Explicitly terminate the entire process group / Windows Job Object now and disarm.
    pub fn kill(&mut self) {
        if !self.armed {
            return;
        }
        self.kill_pg();
        self.armed = false;
    }

    fn kill_pg(&mut self) {
        #[cfg(unix)]
        if let Some(pg) = self.pgid.and_then(valid_child_pgid) {
            use nix::sys::signal::{killpg, Signal};
            let _ = killpg(pg, Signal::SIGKILL);
        }
        #[cfg(windows)]
        if let Some(job) = self.win_job.take() {
            job.terminate();
        }
        #[cfg(not(any(unix, windows)))]
        let _ = self.pgid;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if self.armed {
            self.kill_pg();
        }
    }
}

/// Run `cmd` to completion like [`tokio::process::Command::output`] (stdin
/// null, stdout/stderr captured), but spawned in its own process group /
/// Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) with a
/// [`ProcessGroupGuard`] held across the wait.
///
/// `kill_on_drop` alone signals only the direct child: a dropped future (a
/// tool timeout, Ctrl-C cancel via `run_tool_bounded`, an outer
/// `tokio::time::timeout`) killed `git` but left `git-remote-https`/`ssh`
/// pushing, or `cargo` but left `rustc` compiling. Here, if the returned future
/// is dropped before the child finished, or the wait itself fails, the whole
/// Unix process group or Windows Job Object descendant tree is terminated.
///
/// Wrap it in `tokio::time::timeout` for a deadline: the timeout drops this
/// future, which kills the entire process group / Windows Job Object.
///
/// On Unix, the child is taken out of the terminal's foreground process group, so a
/// terminal Ctrl-C reaches selfware (which cancels and kills the group), not the
/// child directly. Do not use it for interactive children the user drives from
/// the terminal (pagers, `!cmd` passthrough).
///
/// Spawn a `tokio::process::Command`, retrying transient Linux `ETXTBSY`
/// (`ErrorKind::ExecutableFileBusy`) races caused when a sibling thread forks
/// while a freshly written script/binary descriptor is closing.
pub async fn spawn_tokio_retry_etxtbsy(
    cmd: &mut tokio::process::Command,
) -> std::io::Result<tokio::process::Child> {
    let mut attempt = 0u32;
    loop {
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 10 => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Run a synchronous `std::process::Command::output` with bounded pipe capture
/// ([`MAX_GROUPED_OUTPUT_BYTES`] per stream), retrying transient Linux
/// `ETXTBSY` (`ExecutableFileBusy`) both on direct `execve` of `cmd` and when a
/// POSIX wrapper script (`#!/bin/sh\nexec 'target'`) hits `"Text file busy"`
/// (`exit 126`) exec'ing a freshly written target binary.
pub fn std_output_retry_etxtbsy(
    cmd: &mut std::process::Command,
) -> std::io::Result<std::process::Output> {
    std_output_retry_etxtbsy_capped(cmd, MAX_GROUPED_OUTPUT_BYTES)
}

/// Bounded non-blocking reap loop for `std::process::Child` so cleanup paths
/// never block forever on a stuck kernel/pipe wait.
pub(crate) fn wait_std_child_bounded(
    child: &mut std::process::Child,
    timeout: Duration,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
}

/// Run a synchronous probe subprocess (e.g. `<bin> --version`, `sysctl`, `sw_vers`)
/// in its own process group (`process_group(0)` on Unix) with a hard wall-clock
/// `timeout`, per-stream `max_output_bytes` cap, and unconditional `killpg(SIGKILL)`
/// cleanup before reaping the leader so forked descendants can never survive a
/// timed-out or completed probe.
pub fn std_output_bounded_in_process_group(
    cmd: &mut std::process::Command,
    timeout: Duration,
    max_output_bytes: usize,
) -> std::io::Result<std::process::Output> {
    std_output_bounded_in_process_group_cancellable(cmd, timeout, max_output_bytes, &|| false)
}

/// Cancellation-aware variant of [`std_output_bounded_in_process_group`] that polls
/// `is_cancelled` alongside `timeout` and `max_output_bytes`. When `is_cancelled()`
/// returns `true`, the entire spawned process group is immediately `SIGKILL`ed and the
/// leader process is reaped before returning `ErrorKind::Interrupted`.
pub fn std_output_bounded_in_process_group_cancellable(
    cmd: &mut std::process::Command,
    timeout: Duration,
    max_output_bytes: usize,
    is_cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> std::io::Result<std::process::Output> {
    fn run_once_bounded(
        cmd: &mut std::process::Command,
        timeout: Duration,
        max_output_bytes: usize,
        is_cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> std::io::Result<std::process::Output> {
        use std::io::Read;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc, Mutex};

        if is_cancelled() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "probe subprocess cancelled before spawn",
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let mut attempt = 0u32;
        let mut child = loop {
            if is_cancelled() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "probe subprocess cancelled before spawn",
                ));
            }
            match cmd.spawn() {
                Ok(c) => break c,
                Err(err)
                    if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 10 =>
                {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(err) => return Err(err),
            }
        };

        let pgid = child.id();
        let mut guard = ProcessGroupGuard::from_std_child(&child);
        #[cfg(windows)]
        let win_job_weak = guard.win_job.as_ref().map(win_job::WindowsJob::downgrade);
        let aborted = Arc::new(AtomicBool::new(false));
        let reaped_lock = Arc::new(Mutex::new(false));
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        fn terminate_pg_and_reap(
            guard: &mut ProcessGroupGuard,
            child: &mut std::process::Child,
            reaped_lock: &Mutex<bool>,
            kill_direct_child: bool,
        ) -> std::io::Result<Option<std::process::ExitStatus>> {
            {
                let mut reaped = reaped_lock.lock().unwrap_or_else(|e| e.into_inner());
                if !*reaped {
                    // Deliver final `killpg(SIGKILL)` / `TerminateJobObject` while `child`
                    // is still unreaped, then latch `*reaped = true` and disarm `guard`
                    // before unlocking so no detached pipe reader can ever signal `pgid`
                    // post-reap.
                    guard.kill();
                    if kill_direct_child {
                        let _ = child.kill();
                    }
                    *reaped = true;
                } else {
                    guard.disarm();
                }
            }
            match wait_std_child_bounded(child, Duration::from_secs(2))? {
                Some(st) => Ok(Some(st)),
                None if kill_direct_child => child.wait().map(Some),
                None => Ok(None),
            }
        }

        fn spawn_pipe_reader<R: Read + Send + 'static>(
            pipe: Option<R>,
            stream_name: &'static str,
            max_output_bytes: usize,
            aborted: Arc<AtomicBool>,
            reaped_lock: Arc<Mutex<bool>>,
            pgid: u32,
            #[cfg(windows)] win_job_weak: Option<win_job::WindowsJobWeak>,
        ) -> mpsc::Receiver<std::io::Result<Vec<u8>>> {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let res = (|| -> std::io::Result<Vec<u8>> {
                    let mut buf = Vec::new();
                    let Some(mut pipe) = pipe else {
                        return Ok(buf);
                    };
                    let mut chunk = [0u8; 8192];
                    loop {
                        match pipe.read(&mut chunk) {
                            Ok(0) => return Ok(buf),
                            Ok(n) => {
                                if buf.len().saturating_add(n) > max_output_bytes {
                                    aborted.store(true, Ordering::Release);
                                    #[cfg(unix)]
                                    {
                                        let reaped =
                                            reaped_lock.lock().unwrap_or_else(|e| e.into_inner());
                                        if !*reaped {
                                            if let Some(pg) = valid_child_pgid(pgid) {
                                                use nix::sys::signal::{killpg, Signal};
                                                let _ = killpg(pg, Signal::SIGKILL);
                                            }
                                        }
                                    }
                                    #[cfg(windows)]
                                    {
                                        let _ = (&reaped_lock, pgid);
                                        if let Some(ref job) = win_job_weak {
                                            job.terminate();
                                        }
                                    }
                                    #[cfg(not(any(unix, windows)))]
                                    let _ = (&reaped_lock, pgid);
                                    return Err(std::io::Error::other(format!(
                                        "bounded probe subprocess {stream_name} exceeded {max_output_bytes}-byte output limit"
                                    )));
                                }
                                buf.extend_from_slice(&chunk[..n]);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(e) => return Err(e),
                        }
                    }
                })();
                let _ = tx.send(res);
            });
            rx
        }

        let out_rx = spawn_pipe_reader(
            stdout_pipe,
            "stdout",
            max_output_bytes,
            Arc::clone(&aborted),
            Arc::clone(&reaped_lock),
            pgid,
            #[cfg(windows)]
            win_job_weak.clone(),
        );
        let err_rx = spawn_pipe_reader(
            stderr_pipe,
            "stderr",
            max_output_bytes,
            Arc::clone(&aborted),
            Arc::clone(&reaped_lock),
            pgid,
            #[cfg(windows)]
            win_job_weak,
        );

        let deadline = std::time::Instant::now() + timeout;
        #[cfg(not(unix))]
        let mut non_unix_status: Option<std::process::ExitStatus> = None;
        loop {
            if aborted.load(Ordering::Acquire) {
                let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, true);
                let err = out_rx
                    .recv_timeout(Duration::from_millis(100))
                    .ok()
                    .and_then(Result::err)
                    .or_else(|| {
                        err_rx
                            .recv_timeout(Duration::from_millis(100))
                            .ok()
                            .and_then(Result::err)
                    })
                    .unwrap_or_else(|| {
                        std::io::Error::other("bounded probe subprocess exceeded output cap")
                    });
                return Err(err);
            }

            #[cfg(unix)]
            let leader_exited = match process_has_exited_without_reaping(pgid) {
                Ok(exited) => exited,
                Err(wait_err) => {
                    let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, true);
                    return Err(wait_err);
                }
            };
            #[cfg(not(unix))]
            let leader_exited = {
                non_unix_status = child.try_wait()?;
                non_unix_status.is_some()
            };

            if leader_exited {
                break;
            }
            if is_cancelled() {
                let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, true);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "probe subprocess cancelled by graceful shutdown",
                ));
            }
            if std::time::Instant::now() >= deadline {
                let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, true);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("probe subprocess timed out after {timeout:?}"),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // Give stdout/stderr drains a brief slice up to `deadline` before killing any
        // surviving background descendants in `pgid` (leader is still unreaped on Unix,
        // pinning `pgid` against PID reuse).
        let pipe_grace = deadline
            .saturating_duration_since(std::time::Instant::now())
            .min(Duration::from_millis(100));
        let out_first = out_rx.recv_timeout(pipe_grace);
        let err_grace = deadline
            .saturating_duration_since(std::time::Instant::now())
            .min(Duration::from_millis(50));
        let err_first = err_rx.recv_timeout(err_grace);

        // Unconditionally kill the entire process group while `child` is still unreaped,
        // mark `*reaped = true` under `reaped_lock`, disarm `guard`, and only then reap `child`.
        #[cfg(unix)]
        let status = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, false)?
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "probe subprocess leader could not be reaped within grace window",
                )
            })?;
        #[cfg(not(unix))]
        let status = {
            // Terminate any lingering/detached background descendants inside the
            // Windows Job Object before collecting the remaining pipe slices,
            // matching the Unix `terminate_pg_and_reap` behavior above.
            guard.kill();
            match non_unix_status {
                Some(st) => st,
                None => wait_std_child_bounded(&mut child, Duration::from_millis(500))?
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "probe subprocess leader could not be reaped within grace window",
                        )
                    })?,
            }
        };

        let stdout = match out_first {
            Ok(res) => res?,
            Err(_) => out_rx
                .recv_timeout(Duration::from_millis(200))
                .map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "probe subprocess stdout pipe held open past process-group kill",
                    )
                })??,
        };
        let stderr = match err_first {
            Ok(res) => res?,
            Err(_) => err_rx
                .recv_timeout(Duration::from_millis(200))
                .map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "probe subprocess stderr pipe held open past process-group kill",
                    )
                })??,
        };

        Ok(std::process::Output {
            status,
            stdout,
            stderr,
        })
    }

    let overall_deadline = std::time::Instant::now() + timeout;
    let mut subexec_attempt = 0u32;
    loop {
        let remaining = overall_deadline.saturating_duration_since(std::time::Instant::now());
        let step_timeout = if subexec_attempt == 0 {
            timeout
        } else {
            remaining.max(Duration::from_millis(50))
        };
        let out = run_once_bounded(cmd, step_timeout, max_output_bytes, is_cancelled)?;
        let busy_subexec = out.status.code() == Some(126)
            && String::from_utf8_lossy(&out.stderr).contains("Text file busy");
        if busy_subexec
            && subexec_attempt < 10
            && std::time::Instant::now() + Duration::from_millis(20) < overall_deadline
        {
            subexec_attempt += 1;
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        return Ok(out);
    }
}

/// Bounded variant of [`std_output_retry_etxtbsy`] enforcing `max_output_bytes`
/// per stream (`stdout` / `stderr`) and killing the spawned process group fail-closed
/// if either stream exceeds the cap.
pub fn std_output_retry_etxtbsy_capped(
    cmd: &mut std::process::Command,
    max_output_bytes: usize,
) -> std::io::Result<std::process::Output> {
    fn run_once_capped(
        cmd: &mut std::process::Command,
        max_output_bytes: usize,
    ) -> std::io::Result<std::process::Output> {
        use std::io::Read;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let mut child = cmd.spawn()?;
        let pgid = child.id();
        let mut guard = ProcessGroupGuard::from_std_child(&child);
        #[cfg(windows)]
        let win_job_weak = guard.win_job.as_ref().map(win_job::WindowsJob::downgrade);
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let aborted = Arc::new(AtomicBool::new(false));

        fn read_sync_capped<R: Read>(
            pipe: Option<R>,
            stream_name: &'static str,
            max_output_bytes: usize,
            aborted: &AtomicBool,
            pgid: u32,
            #[cfg(windows)] win_job_weak: Option<&win_job::WindowsJobWeak>,
        ) -> std::io::Result<Vec<u8>> {
            let mut buf = Vec::new();
            let Some(mut pipe) = pipe else {
                return Ok(buf);
            };
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => return Ok(buf),
                    Ok(n) => {
                        if buf.len().saturating_add(n) > max_output_bytes {
                            aborted.store(true, Ordering::Release);
                            #[cfg(unix)]
                            if let Some(pg) = valid_child_pgid(pgid) {
                                use nix::sys::signal::{killpg, Signal};
                                let _ = killpg(pg, Signal::SIGKILL);
                            }
                            #[cfg(windows)]
                            {
                                let _ = pgid;
                                if let Some(job) = win_job_weak {
                                    job.terminate();
                                }
                            }
                            #[cfg(not(any(unix, windows)))]
                            let _ = pgid;
                            return Err(std::io::Error::other(format!(
                                "grouped subprocess {stream_name} exceeded {max_output_bytes}-byte output limit"
                            )));
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            }
        }

        let (stdout_res, stderr_res) = std::thread::scope(|s| {
            let aborted_out = Arc::clone(&aborted);
            let aborted_err = Arc::clone(&aborted);
            #[cfg(windows)]
            let win_job_out = win_job_weak.clone();
            #[cfg(windows)]
            let win_job_err = win_job_weak;
            let out_h = s.spawn(move || {
                read_sync_capped(
                    stdout_pipe,
                    "stdout",
                    max_output_bytes,
                    &aborted_out,
                    pgid,
                    #[cfg(windows)]
                    win_job_out.as_ref(),
                )
            });
            let err_h = s.spawn(move || {
                read_sync_capped(
                    stderr_pipe,
                    "stderr",
                    max_output_bytes,
                    &aborted_err,
                    pgid,
                    #[cfg(windows)]
                    win_job_err.as_ref(),
                )
            });
            let out_r = out_h
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("stdout reader panicked")));
            let err_r = err_h
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("stderr reader panicked")));
            (out_r, err_r)
        });

        if aborted.load(Ordering::Acquire) || stdout_res.is_err() || stderr_res.is_err() {
            guard.kill();
            let _ = child.kill();
            let _ = wait_std_child_bounded(&mut child, Duration::from_secs(2));
            let err = stdout_res
                .err()
                .or_else(|| stderr_res.err())
                .unwrap_or_else(|| std::io::Error::other("grouped subprocess output aborted"));
            return Err(err);
        }

        let status = child.wait()?;
        guard.disarm();
        Ok(std::process::Output {
            status,
            stdout: stdout_res?,
            stderr: stderr_res?,
        })
    }

    let mut attempt = 0u32;
    loop {
        match run_once_capped(cmd, max_output_bytes) {
            Ok(out) => {
                let busy_subexec = out.status.code() == Some(126)
                    && String::from_utf8_lossy(&out.stderr).contains("Text file busy");
                if busy_subexec && attempt < 10 {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                return Ok(out);
            }
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 10 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    }
}

pub async fn output_in_process_group(
    cmd: &mut tokio::process::Command,
) -> std::io::Result<std::process::Output> {
    output_in_process_group_capped(cmd, MAX_GROUPED_OUTPUT_BYTES).await
}

/// Bounded variant of [`output_in_process_group`]: kills the entire process group
/// and fails closed with `io::Error` if `stdout` or `stderr` exceeds `max_output_bytes`.
pub async fn output_in_process_group_capped(
    cmd: &mut tokio::process::Command,
    max_output_bytes: usize,
) -> std::io::Result<std::process::Output> {
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.kill_on_drop(true);
    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let mut child = spawn_tokio_retry_etxtbsy(cmd).await?;
    let mut guard = ProcessGroupGuard::from_tokio_child(&child);
    // Keep the leader unreaped until inherited output pipes have reached EOF.
    // Otherwise a descendant can hold a pipe open after the leader was reaped,
    // and an outer timeout can drop the still-armed guard after that numeric
    // pgid has already been reused by an unrelated process group.
    match wait_with_output_without_reaping_capped(&mut child, max_output_bytes).await {
        Ok(output) => {
            guard.disarm();
            Ok(output)
        }
        Err(err) => {
            guard.kill();
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            Err(err)
        }
    }
}

/// Method form of [`output_in_process_group`] for builder chains:
/// `Command::new("git").args([..]).output_grouped().await`.
pub trait GroupedOutputExt {
    /// See [`output_in_process_group`].
    fn output_grouped(
        &mut self,
    ) -> impl std::future::Future<Output = std::io::Result<std::process::Output>> + Send + '_;

    /// See [`output_in_process_group_capped`].
    fn output_grouped_capped(
        &mut self,
        max_output_bytes: usize,
    ) -> impl std::future::Future<Output = std::io::Result<std::process::Output>> + Send + '_;
}

impl GroupedOutputExt for tokio::process::Command {
    fn output_grouped(
        &mut self,
    ) -> impl std::future::Future<Output = std::io::Result<std::process::Output>> + Send + '_ {
        output_in_process_group(self)
    }

    fn output_grouped_capped(
        &mut self,
        max_output_bytes: usize,
    ) -> impl std::future::Future<Output = std::io::Result<std::process::Output>> + Send + '_ {
        output_in_process_group_capped(self, max_output_bytes)
    }
}

/// Read an async reader (stdout/stderr pipe) up to `max_bytes`, continuing to consume
/// and discard remaining bytes until EOF so the child process never deadlocks on a full pipe.
///
/// Returns `(kept_bytes, total_bytes_drained, truncated)` where `truncated` is `true` iff
/// `total_bytes_drained > max_bytes as u64`.
pub async fn drain_capped_with_stats<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> (Vec<u8>, u64, bool) {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                total_bytes = total_bytes.saturating_add(n as u64);
                if buf.len() < max_bytes {
                    let take = n.min(max_bytes - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
                // Discard excess output to keep pipe drained without unbounded RAM
            }
        }
    }
    let truncated = total_bytes > max_bytes as u64;
    (buf, total_bytes, truncated)
}

/// Read an async reader (stdout/stderr pipe) up to `max_bytes`, continuing to consume
/// and discard remaining bytes until EOF so the child process never deadlocks on a full pipe.
pub async fn drain_capped<R: tokio::io::AsyncRead + Unpin>(reader: R, max_bytes: usize) -> Vec<u8> {
    drain_capped_with_stats(reader, max_bytes).await.0
}

/// Output captured from a bounded command run.
#[derive(Debug, Clone)]
pub struct BoundedCommandOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: std::process::ExitStatus,
    /// Whether lingering descendant processes had to be killed after the parent process exited.
    pub killed_descendants: bool,
    /// Total bytes drained from stdout pipe before EOF (including bytes discarded above `max_output_bytes`).
    pub stdout_total_bytes: u64,
    /// Total bytes drained from stderr pipe before EOF (including bytes discarded above `max_output_bytes`).
    pub stderr_total_bytes: u64,
    /// True iff `stdout_total_bytes > max_output_bytes as u64`.
    pub stdout_truncated: bool,
    /// True iff `stderr_total_bytes > max_output_bytes as u64`.
    pub stderr_truncated: bool,
}

impl BoundedCommandOutput {
    /// Return true if the process exited with code 0 AND no descendant processes had to be killed.
    pub fn success(&self) -> bool {
        !self.killed_descendants && self.status.success()
    }

    /// Return the exit code. If descendants were forcibly killed, return Some(-1).
    pub fn exit_code(&self) -> Option<i32> {
        if self.killed_descendants {
            Some(-1)
        } else {
            self.status.code()
        }
    }

    /// Return true if either stdout or stderr exceeded `max_output_bytes` during capture.
    pub fn any_stream_truncated(&self) -> bool {
        self.stdout_truncated || self.stderr_truncated
    }

    /// Bytes discarded from stdout during bounded capture.
    pub fn stdout_omitted_bytes(&self) -> u64 {
        self.stdout_total_bytes
            .saturating_sub(self.stdout.len() as u64)
    }

    /// Bytes discarded from stderr during bounded capture.
    pub fn stderr_omitted_bytes(&self) -> u64 {
        self.stderr_total_bytes
            .saturating_sub(self.stderr.len() as u64)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CommandRunError {
    #[error("Failed to spawn command: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("Command timed out after {0:?}")]
    Timeout(Duration),
    #[error("IO error waiting for command: {0}")]
    Io(#[source] std::io::Error),
}

/// Grace period for the output drains after the direct child has exited.
pub const DRAIN_GRACE: Duration = Duration::from_secs(1);
/// Final wait for the output drains after the process group was killed.
pub const DRAIN_AFTER_KILL: Duration = Duration::from_millis(500);

pub(crate) type DrainStats = (Vec<u8>, u64, bool);

pub(crate) type DrainSlot<'a, T = Vec<u8>> =
    (&'a mut tokio::task::JoinHandle<T>, &'a mut Option<T>);

/// Poll both drain tasks concurrently until `deadline`, storing each finished
/// task's output in its slot. A handle whose slot is already filled is never
/// polled again; a handle that is still pending at the deadline is left
/// unpolled-to-completion and is safe to poll again later.
pub(crate) async fn collect_drains_until<T: Default>(
    deadline: tokio::time::Instant,
    stdout: DrainSlot<'_, T>,
    stderr: DrainSlot<'_, T>,
) {
    async fn one<T: Default>(deadline: tokio::time::Instant, (task, slot): DrainSlot<'_, T>) {
        if slot.is_some() {
            return;
        }
        if let Ok(res) = tokio::time::timeout_at(deadline, &mut *task).await {
            // A JoinError (drain panicked/cancelled) still counts as finished:
            // the handle is complete and must not be polled again.
            *slot = Some(res.unwrap_or_default());
        }
    }
    tokio::join!(one(deadline, stdout), one(deadline, stderr));
}

/// Wait until a child has exited while keeping its process id reserved on
/// Unix. The returned status is `None` there because the child deliberately
/// remains an unreaped zombie; callers must reap it with [`tokio::process::Child::wait`]
/// after they have finished any process-group cleanup. On other platforms the
/// child is reaped here and its status is returned.
///
/// Keeping the leader unreaped matters when a descendant inherits a captured
/// stdout/stderr pipe. If the leader were reaped before a bounded drain wait,
/// its pid could be reused and a later `killpg(stored_pid)` could signal an
/// unrelated process group.
pub(crate) async fn wait_for_exit_without_reaping(
    child: &mut tokio::process::Child,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    #[cfg(unix)]
    {
        let pid = child.id().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot observe an already-reaped child",
            )
        })?;
        loop {
            if process_has_exited_without_reaping(pid)? {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    #[cfg(not(unix))]
    {
        child.wait().await.map(Some)
    }
}

/// Observe a mutex-owned long-lived child exiting without holding its mutex
/// for the whole lifetime of the process. On Unix the normal path uses
/// `WNOWAIT`, preserving the leader until its owner can tear down descendants;
/// if that probe fails, `try_wait` either proves the child is still live or
/// reaps it before this function reports completion.
pub(crate) async fn wait_for_locked_child_exit(child: &tokio::sync::Mutex<tokio::process::Child>) {
    loop {
        let exited = {
            let mut child = child.lock().await;
            #[cfg(unix)]
            {
                match child.id() {
                    None => true,
                    Some(pid) => match process_has_exited_without_reaping(pid) {
                        Ok(exited) => exited,
                        Err(_) => matches!(child.try_wait(), Ok(Some(_))),
                    },
                }
            }
            #[cfg(not(unix))]
            {
                matches!(child.try_wait(), Ok(Some(_)))
            }
        };
        if exited {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Collect a child's piped stdout/stderr while keeping its process-group
/// leader unreaped until both pipes reach EOF.
///
/// This has the same successful result as `Child::wait_with_output`, but is
/// safe to use while a [`ProcessGroupGuard`] retains the child's pid. Tokio's
/// helper may reap the direct child before a background descendant closes an
/// inherited pipe; cancellation during that interval would otherwise let the
/// guard signal a recycled process-group id.
pub(crate) async fn wait_with_output_without_reaping(
    child: &mut tokio::process::Child,
) -> std::io::Result<std::process::Output> {
    wait_with_output_without_reaping_capped(child, MAX_GROUPED_OUTPUT_BYTES).await
}

/// Bounded variant of [`wait_with_output_without_reaping`]: reads `stdout` and
/// `stderr` in fixed chunks up to `max_output_bytes` per stream and aborts
/// immediately with `io::Error` if either stream exceeds `max_output_bytes`.
pub(crate) async fn wait_with_output_without_reaping_capped(
    child: &mut tokio::process::Child,
    max_output_bytes: usize,
) -> std::io::Result<std::process::Output> {
    async fn read_capped_or_fail<R: tokio::io::AsyncRead + Unpin>(
        pipe: Option<R>,
        stream_name: &'static str,
        max_output_bytes: usize,
    ) -> std::io::Result<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 8192];
            loop {
                let n = pipe.read(&mut chunk).await?;
                if n == 0 {
                    break;
                }
                if bytes.len().saturating_add(n) > max_output_bytes {
                    return Err(std::io::Error::other(format!(
                        "grouped subprocess {stream_name} exceeded {max_output_bytes}-byte output limit"
                    )));
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
        }
        Ok(bytes)
    }

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (status_before_reap, stdout, stderr) = tokio::try_join!(
        wait_for_exit_without_reaping(child),
        read_capped_or_fail(stdout, "stdout", max_output_bytes),
        read_capped_or_fail(stderr, "stderr", max_output_bytes),
    )?;
    let status = match status_before_reap {
        Some(status) => status,
        None => child.wait().await?,
    };
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Result of probing whether any process remains in Unix process group `pgid`
/// after the group leader has been reaped (`killpg(pgid, None)` / `kill(-pgid, 0)`).
///
/// Signal `0` (`None`) performs a pure kernel process-group table existence probe
/// without delivering any signal (`P1 #6e`, `AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProcessGroupEmptyProbe {
    /// `kill(-pgid, 0)` returned `ESRCH` — zero processes remain in `pgid`.
    VerifiedEmpty,
    /// At least one process in `pgid` remained present after bounded polling (`Ok(())` or `EPERM`).
    SurvivorsRemain { pgid: u32 },
    /// Non-Unix target or `pgid == 0` where process-group membership cannot be queried via `killpg`.
    Unverified,
}

impl ProcessGroupEmptyProbe {
    /// Returns `true` iff `kill(-pgid, 0)` explicitly confirmed `ESRCH` (zero surviving members).
    pub const fn is_verified_empty(self) -> bool {
        matches!(self, Self::VerifiedEmpty)
    }
}

/// Poll `killpg(pgid, None)` (`kill(-pgid, 0)`) up to `timeout` after reaping a
/// process-group leader to verify whether zero processes remain in `pgid`.
///
/// Never sends any real signal (`SIGTERM`/`SIGKILL`), so it is completely safe
/// after `leader_reaped`.
pub fn verify_process_group_empty_bounded(pgid: u32, timeout: Duration) -> ProcessGroupEmptyProbe {
    #[cfg(unix)]
    {
        use nix::errno::Errno;
        use nix::sys::signal::killpg;

        let Some(pg) = valid_child_pgid(pgid) else {
            return ProcessGroupEmptyProbe::Unverified;
        };
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match killpg(pg, None) {
                Err(Errno::ESRCH) => return ProcessGroupEmptyProbe::VerifiedEmpty,
                Ok(()) | Err(Errno::EPERM) => {
                    if std::time::Instant::now() >= deadline {
                        return ProcessGroupEmptyProbe::SurvivorsRemain { pgid };
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return ProcessGroupEmptyProbe::Unverified,
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pgid, timeout);
        ProcessGroupEmptyProbe::Unverified
    }
}

/// One nonblocking `waitid(WNOWAIT)` probe. Keeping `siginfo_t` inside this
/// synchronous helper also ensures the async waiter remains `Send`: several
/// libc targets represent siginfo with raw pointers.
#[cfg(unix)]
pub(crate) fn process_has_exited_without_reaping(pid: u32) -> std::io::Result<bool> {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(unsafe { info.si_pid() } != 0);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Execute a command with bounded output memory, process-group / Windows Job Object
/// isolation, and timeout enforcement.
///
/// Guarantees:
/// 1. The command runs in its own Unix process group or Windows Job Object
///    (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).
/// 2. If the returned future is dropped or cancelled, the entire process tree
///    (including grandchildren) is terminated via [`ProcessGroupGuard`].
/// 3. Stdout and stderr are drained concurrently into buffers capped at `max_output_bytes`.
///    Remaining output is drained and discarded to prevent pipe-buffer deadlocks without OOM.
/// 4. If the timeout expires, the whole process tree is terminated and `CommandRunError::Timeout` is returned.
pub async fn run_command_bounded(
    mut cmd: tokio::process::Command,
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<BoundedCommandOutput, CommandRunError> {
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.kill_on_drop(true);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());

    let mut child = spawn_tokio_retry_etxtbsy(&mut cmd)
        .await
        .map_err(CommandRunError::Spawn)?;
    let mut pg_guard = ProcessGroupGuard::from_tokio_child(&child);

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let mut stdout_task = tokio::spawn(async move {
        match stdout_pipe {
            Some(s) => drain_capped_with_stats(s, max_output_bytes).await,
            None => (Vec::new(), 0, false),
        }
    });
    let mut stderr_task = tokio::spawn(async move {
        match stderr_pipe {
            Some(s) => drain_capped_with_stats(s, max_output_bytes).await,
            None => (Vec::new(), 0, false),
        }
    });

    let wait_res = tokio::time::timeout(timeout, wait_for_exit_without_reaping(&mut child)).await;
    let status_before_drain = match wait_res {
        Ok(Ok(status)) => status,
        Ok(Err(e)) => {
            pg_guard.kill();
            let _ = child.kill().await;
            let _ = child.wait().await;
            stdout_task.abort();
            stderr_task.abort();
            return Err(CommandRunError::Io(e));
        }
        Err(_) => {
            pg_guard.kill();
            let _ = child.kill().await;
            let _ = child.wait().await;
            stdout_task.abort();
            stderr_task.abort();
            return Err(CommandRunError::Timeout(timeout));
        }
    };

    // Await the drains with a short grace period so a backgrounded
    // descendant holding the pipes open cannot block the caller indefinitely.
    //
    // Each drain has its own result slot and a handle is only polled while
    // its slot is empty: a JoinHandle that completed during the grace period
    // must never be polled again (Tokio panics "JoinHandle polled after
    // completion"), and its output must survive into the result.
    let mut stdout_slot: Option<DrainStats> = None;
    let mut stderr_slot: Option<DrainStats> = None;
    collect_drains_until(
        tokio::time::Instant::now() + DRAIN_GRACE,
        (&mut stdout_task, &mut stdout_slot),
        (&mut stderr_task, &mut stderr_slot),
    )
    .await;

    let killed_descendants = stdout_slot.is_none() || stderr_slot.is_none();
    if killed_descendants {
        // Descendants are still running and holding a pipe open. Kill the
        // process group; with it gone, the pipe write ends close and the
        // remaining drain(s) reach EOF.
        pg_guard.kill();
        collect_drains_until(
            tokio::time::Instant::now() + DRAIN_AFTER_KILL,
            (&mut stdout_task, &mut stdout_slot),
            (&mut stderr_task, &mut stderr_slot),
        )
        .await;
        // A descendant that escaped the process group (e.g. setsid) can still
        // hold a pipe: abort only the drains that never finished.
        if stdout_slot.is_none() {
            stdout_task.abort();
        }
        if stderr_slot.is_none() {
            stderr_task.abort();
        }
    }
    let (stdout_bytes, stdout_total_bytes, stdout_truncated) = stdout_slot.unwrap_or_default();
    let (mut stderr_bytes, mut stderr_total_bytes, stderr_truncated) =
        stderr_slot.unwrap_or_default();

    // On Unix the leader stayed unreaped until every possible `killpg` above
    // was complete, so its process-group identity could not be recycled. Other
    // platforms already returned the reaped status from the wait helper.
    let status = match status_before_drain {
        Some(status) => status,
        None => child.wait().await.map_err(CommandRunError::Io)?,
    };

    pg_guard.disarm();

    if killed_descendants {
        let prev_len = stderr_bytes.len();
        if !stderr_bytes.is_empty() && !stderr_bytes.ends_with(b"\n") {
            stderr_bytes.push(b'\n');
        }
        stderr_bytes.extend_from_slice(
            format!(
                "[process_guard] Process group had lingering descendant processes that were killed after {:?} grace period.\n",
                DRAIN_GRACE
            )
            .as_bytes(),
        );
        let added = stderr_bytes.len().saturating_sub(prev_len) as u64;
        stderr_total_bytes = stderr_total_bytes.saturating_add(added);
    }

    Ok(BoundedCommandOutput {
        stdout: stdout_bytes,
        stderr: stderr_bytes,
        status,
        killed_descendants,
        stdout_total_bytes,
        stderr_total_bytes,
        stdout_truncated,
        stderr_truncated,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[tokio::test]
    async fn test_drain_capped_with_stats_exact_boundary_not_truncated() {
        let exact = vec![b'x'; 128];
        let (kept, total, truncated) =
            drain_capped_with_stats(std::io::Cursor::new(exact), 128).await;
        assert_eq!(kept.len(), 128);
        assert_eq!(total, 128);
        assert!(!truncated, "exact max_bytes must not report truncated");

        let over = vec![b'x'; 129];
        let (kept_over, total_over, truncated_over) =
            drain_capped_with_stats(std::io::Cursor::new(over), 128).await;
        assert_eq!(kept_over.len(), 128);
        assert_eq!(total_over, 129);
        assert!(truncated_over, "max_bytes + 1 must report truncated");
    }

    #[tokio::test]
    async fn test_run_command_bounded_success() {
        #[cfg(not(windows))]
        let cmd = {
            let mut c = tokio::process::Command::new("echo");
            c.arg("hello world");
            c
        };
        #[cfg(windows)]
        let cmd = {
            let mut c = tokio::process::Command::new("cmd");
            c.args(["/C", "echo hello world"]);
            c
        };

        let output = run_command_bounded(cmd, Duration::from_secs(5), 10_000)
            .await
            .expect("echo should succeed");

        assert!(output.success());
        assert_eq!(output.exit_code(), Some(0));
        assert!(!output.killed_descendants);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "hello world"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn test_run_command_bounded_kills_lingering_descendants_and_reports_failure() {
        // Parent prints output and exits immediately, but backgrounds a sleep 30 descendant
        // that holds stdout/stderr pipes open.
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg("(sleep 30 &); echo 'parent output'");

        let output = run_command_bounded(cmd, Duration::from_secs(5), 10_000)
            .await
            .expect("command should run and terminate descendants");

        // The 1s grace period should elapse, descendants killed, output collected.
        assert!(
            output.killed_descendants,
            "lingering sleep 30 must be marked as killed descendants"
        );
        assert!(
            !output.success(),
            "killed descendants must not report success: true"
        );
        assert_eq!(
            output.exit_code(),
            Some(-1),
            "killed descendants must report exit code -1"
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("parent output"),
            "stdout output produced by parent before exit must be preserved"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("[process_guard] Process group had lingering descendant"),
            "stderr must contain diagnostic message"
        );
    }

    /// Regression: the first drain wait used to time out after ONE pipe had
    /// already hit EOF (its JoinHandle completed inside `join!`), and the retry
    /// `join!` re-polled that completed JoinHandle -> Tokio panic
    /// "JoinHandle polled after completion", losing the captured output.
    #[tokio::test]
    #[cfg(unix)]
    async fn test_run_command_bounded_one_pipe_closed_other_held_does_not_panic() {
        // stdout closes as soon as the shell exits (nothing else holds it), but
        // the backgrounded `sleep` inherits stderr and keeps it open.
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg("echo stdout-before-close; exec 1>&-; sleep 5 & echo stderr-line >&2");

        let started = std::time::Instant::now();
        let output = run_command_bounded(cmd, Duration::from_secs(10), 10_000)
            .await
            .expect("command should run and terminate descendants");

        assert!(
            started.elapsed() < Duration::from_secs(4),
            "bounded drain must not wait for the 5s descendant, took {:?}",
            started.elapsed()
        );
        assert!(
            output.killed_descendants,
            "lingering sleep holding stderr must be reported as killed descendants"
        );
        assert!(!output.success());
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("stdout-before-close"),
            "stdout captured before the first grace period expired must be preserved, got {:?}",
            String::from_utf8_lossy(&output.stdout)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("stderr-line"),
            "stderr drained after the process-group kill must be preserved, got {stderr:?}"
        );
        assert!(stderr.contains("[process_guard] Process group had lingering descendant"));
    }

    /// Test support: a `sh` stub that records its own pid, forks a
    /// `sleep 60` grandchild, records that pid too, and waits. Returns the
    /// stub path and the two pid files.
    #[cfg(unix)]
    pub(crate) fn forking_stub(
        dir: &std::path::Path,
        name: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let pidfile = dir.join(format!("{name}.pid"));
        let sleep_pidfile = dir.join(format!("{name}.sleep.pid"));
        let stub = dir.join(name);
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nsleep 60 &\necho $! > '{}'\nwait\n",
                pidfile.display(),
                sleep_pidfile.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        (stub, pidfile, sleep_pidfile)
    }

    /// Test support: poll a pid file until it holds a pid or `deadline`.
    #[cfg(unix)]
    pub(crate) async fn wait_for_pidfile(
        path: &std::path::Path,
        deadline: std::time::Instant,
    ) -> Option<i32> {
        loop {
            if let Some(pid) = std::fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse().ok())
            {
                return Some(pid);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Test support: true while `pid` exists and is not a zombie.
    #[cfg(unix)]
    pub(crate) fn pid_is_running(pid: i32) -> bool {
        use nix::sys::signal::kill;
        use nix::unistd::Pid;
        if kill(Pid::from_raw(pid), None).is_err() {
            return false;
        }
        // A killed grandchild is reparented to init and reaped promptly; a
        // zombie still answers kill(0). `ps -o stat=` works on macOS and Linux.
        use crate::safety::process_env::SanitizedEnvExt;
        let stat = std::process::Command::new("ps")
            .sanitized_env()
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        !(stat.is_empty() || stat.starts_with('Z'))
    }

    /// Test support: wait up to ~15s for every pid to be gone.
    #[cfg(unix)]
    pub(crate) async fn all_gone(pids: &[i32]) -> bool {
        for _ in 0..150 {
            if pids.iter().all(|p| !pid_is_running(*p)) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// Drive `fut` until the stub recorded both pids, then return them with
    /// the still-pending future (panics if it finished first).
    #[cfg(unix)]
    pub(crate) async fn pids_while_running<F: std::future::Future + Unpin>(
        fut: &mut F,
        pidfile: &std::path::Path,
        sleep_pidfile: &std::path::Path,
    ) -> (i32, i32) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let pids = async {
            (
                wait_for_pidfile(pidfile, deadline).await,
                wait_for_pidfile(sleep_pidfile, deadline).await,
            )
        };
        let (a, b) = tokio::select! {
            pids = pids => pids,
            _ = fut => panic!("command finished before it could be cancelled"),
        };
        (
            a.expect("stub wrote its pid"),
            b.expect("stub wrote the grandchild pid"),
        )
    }

    /// Cancel (future dropped mid-wait, as `run_tool_bounded` does on
    /// Ctrl-C) must kill the grandchild, not only the direct child.
    #[tokio::test]
    #[cfg(unix)]
    async fn output_in_process_group_drop_kills_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let (stub, pidfile, sleep_pidfile) = forking_stub(dir.path(), "stub");
        let mut cmd = tokio::process::Command::new(&stub);
        cmd.current_dir(dir.path());
        let mut fut = Box::pin(output_in_process_group(&mut cmd));
        let (child, grandchild) = pids_while_running(&mut fut, &pidfile, &sleep_pidfile).await;
        drop(fut);
        assert!(
            all_gone(&[child, grandchild]).await,
            "dropped future must kill child {child} and grandchild {grandchild}"
        );
    }

    /// A `tokio::time::timeout` around the helper drops it at the deadline:
    /// the whole group dies.
    #[tokio::test]
    #[cfg(unix)]
    async fn output_in_process_group_timeout_kills_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let (stub, pidfile, sleep_pidfile) = forking_stub(dir.path(), "stub");
        let mut cmd = tokio::process::Command::new(&stub);
        cmd.current_dir(dir.path());
        let mut fut = Box::pin(output_in_process_group(&mut cmd));
        let (child, grandchild) = pids_while_running(&mut fut, &pidfile, &sleep_pidfile).await;
        let res = tokio::time::timeout(Duration::from_millis(200), fut).await;
        assert!(res.is_err(), "hung stub must time out");
        assert!(all_gone(&[child, grandchild]).await);
    }

    /// Regression: `Child::wait_with_output` can reap the group leader first
    /// and then wait on a pipe inherited by a background child. If an outer
    /// timeout fires in that interval, an armed guard must still have a live
    /// (zombie) leader pinning the pgid it signals.
    #[tokio::test]
    #[cfg(unix)]
    async fn output_timeout_after_parent_exit_kills_pipe_holding_descendant() {
        let dir = tempfile::tempdir().unwrap();
        let sleep_pidfile = dir.path().join("sleep.pid");
        let mut cmd = tokio::process::Command::new("sh");
        cmd.current_dir(dir.path());
        cmd.arg("-c").arg(format!(
            "sleep 60 & echo $! > '{}'; exit 0",
            sleep_pidfile.display()
        ));

        let mut fut = Box::pin(output_in_process_group(&mut cmd));
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let descendant = tokio::select! {
            pid = wait_for_pidfile(&sleep_pidfile, deadline) => pid.expect("shell recorded background pid"),
            _ = &mut fut => panic!("inherited stdout/stderr should keep output collection pending"),
        };
        let result = tokio::time::timeout(Duration::from_millis(200), fut).await;
        assert!(
            result.is_err(),
            "inherited stdout/stderr should keep output collection pending"
        );
        assert!(
            all_gone(&[descendant]).await,
            "timeout must kill pipe-holding descendant {descendant}"
        );
    }

    /// Same guarantee for `run_command_bounded` (cargo_*, npm/pip/yarn, hook
    /// commands): a dropped future kills the grandchild.
    #[tokio::test]
    #[cfg(unix)]
    async fn run_command_bounded_drop_kills_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let (stub, pidfile, sleep_pidfile) = forking_stub(dir.path(), "stub");
        let mut cmd = tokio::process::Command::new(&stub);
        cmd.current_dir(dir.path());
        let mut fut = Box::pin(run_command_bounded(cmd, Duration::from_secs(60), 10_000));
        let (child, grandchild) = pids_while_running(&mut fut, &pidfile, &sleep_pidfile).await;
        drop(fut);
        assert!(all_gone(&[child, grandchild]).await);
    }

    #[tokio::test]
    async fn output_in_process_group_collects_output() {
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = tokio::process::Command::new("sh");
            c.current_dir(std::env::temp_dir());
            c.args(["-c", "echo out; echo err >&2; exit 3"]);
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = tokio::process::Command::new("cmd");
            c.current_dir(std::env::temp_dir());
            c.args(["/C", "echo out& echo err>&2& exit /b 3"]);
            c
        };
        let out = output_in_process_group(&mut cmd).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "out");
        assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "err");
        assert_eq!(out.status.code(), Some(3));
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn output_grouped_capped_kills_runaway_process_group_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let leader_pidfile = dir.path().join("leader.pid");
        let desc_pidfile = dir.path().join("desc.pid");
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(format!(
            "echo $$ > '{}'; sleep 60 & echo $! > '{}'; yes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            leader_pidfile.display(),
            desc_pidfile.display()
        ));

        let err =
            tokio::time::timeout(Duration::from_secs(5), cmd.output_grouped_capped(16 * 1024))
                .await
                .expect("capped output_grouped must abort promptly on flood")
                .expect_err("runaway yes flood must fail closed when exceeding cap");
        assert!(
            err.to_string().contains("exceeded 16384-byte output limit"),
            "unexpected error: {err}"
        );
        let mut pids = Vec::new();
        if let Some(pid) = wait_for_pidfile(
            &leader_pidfile,
            std::time::Instant::now() + Duration::from_millis(300),
        )
        .await
        {
            pids.push(pid);
        }
        if let Some(pid) = wait_for_pidfile(
            &desc_pidfile,
            std::time::Instant::now() + Duration::from_millis(300),
        )
        .await
        {
            pids.push(pid);
        }
        assert!(
            !pids.is_empty(),
            "expected spawned shell to record leader/descendant pids"
        );
        assert!(
            all_gone(&pids).await,
            "runaway process group {pids:?} must be killed and reaped"
        );
    }

    #[test]
    #[cfg(unix)]
    fn std_output_retry_etxtbsy_capped_kills_runaway_stdout_fail_closed() {
        let mut cmd = std::process::Command::new("yes");
        cmd.arg("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
        let err = std_output_retry_etxtbsy_capped(&mut cmd, 8192)
            .expect_err("synchronous capped grouped output must reject yes flood");
        assert!(
            err.to_string().contains("exceeded 8192-byte output limit"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn std_output_bounded_in_process_group_kills_descendants_on_timeout_and_early_leader_exit(
    ) {
        let dir = tempfile::tempdir().unwrap();

        // 1. Timed-out `--version` probe that forks a `sleep 60` grandchild: both die.
        let (stub, pidfile, sleep_pidfile) = forking_stub(dir.path(), "hung_version_probe");
        let stub_clone = stub.clone();
        let res = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&stub_clone);
            cmd.arg("--version");
            std_output_bounded_in_process_group(&mut cmd, Duration::from_millis(1500), 64 * 1024)
        })
        .await
        .unwrap();
        let err = res.expect_err("hung --version probe must time out");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let leader = wait_for_pidfile(&pidfile, deadline)
            .await
            .expect("leader pid");
        let desc = wait_for_pidfile(&sleep_pidfile, deadline)
            .await
            .expect("descendant pid");
        assert!(
            all_gone(&[leader, desc]).await,
            "timed-out version probe must kill both leader {leader} and descendant {desc}"
        );

        // 2. Fast `--version` probe whose leader prints version, detaches stdio on a background
        //    child, and exits immediately: output succeeds AND background descendant is killed.
        let detached_pidfile = dir.path().join("detached_desc.pid");
        let fast_script = dir.path().join("fast_forking_version_probe");
        std::fs::write(
            &fast_script,
            format!(
                "#!/bin/sh\nsleep 60 </dev/null >/dev/null 2>&1 &\necho $! > '{}'\necho 'version 8888 (mock)'\nexit 0\n",
                detached_pidfile.display()
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fast_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let fast_clone = fast_script.clone();
        let out = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&fast_clone);
            cmd.arg("--version");
            std_output_bounded_in_process_group(&mut cmd, Duration::from_secs(2), 64 * 1024)
        })
        .await
        .unwrap()
        .expect("fast version probe succeeds");
        assert!(String::from_utf8_lossy(&out.stdout).contains("version 8888"));
        let detached_desc = wait_for_pidfile(
            &detached_pidfile,
            std::time::Instant::now() + Duration::from_secs(1),
        )
        .await
        .expect("detached descendant pid");
        assert!(
            all_gone(&[detached_desc]).await,
            "completed version probe must also kill forked background descendant {detached_desc}"
        );

        // 3. Output-cap breach in `std_output_bounded_in_process_group` kills both leader and
        //    forked grandchild before reaping and fails closed with cap error.
        let flood_leader_pid = dir.path().join("flood_leader.pid");
        let flood_desc_pid = dir.path().join("flood_desc.pid");
        let flood_script = dir.path().join("flood_version_probe");
        std::fs::write(
            &flood_script,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nsleep 60 &\necho $! > '{}'\nyes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n",
                flood_leader_pid.display(),
                flood_desc_pid.display()
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&flood_script, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let flood_clone = flood_script.clone();
        let flood_err = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&flood_clone);
            std_output_bounded_in_process_group(&mut cmd, Duration::from_secs(5), 4096)
        })
        .await
        .unwrap()
        .expect_err("flooding version probe must fail closed on output cap");
        assert!(
            flood_err
                .to_string()
                .contains("exceeded 4096-byte output limit"),
            "unexpected flood error: {flood_err}"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let fl_leader = wait_for_pidfile(&flood_leader_pid, deadline)
            .await
            .expect("flood leader pid");
        let fl_desc = wait_for_pidfile(&flood_desc_pid, deadline)
            .await
            .expect("flood descendant pid");
        assert!(
            all_gone(&[fl_leader, fl_desc]).await,
            "capped probe must kill both leader {fl_leader} and descendant {fl_desc}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn verify_process_group_empty_bounded_distinguishes_esrch_from_lingering_group_member() {
        use std::os::unix::process::CommandExt;

        struct KillAndReapOnDrop(Option<std::process::Child>);
        impl Drop for KillAndReapOnDrop {
            fn drop(&mut self) {
                if let Some(mut c) = self.0.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        }

        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0);
        let child = cmd.spawn().expect("spawn sleep in process_group(0)");
        let pgid = child.id();
        let mut child_guard = KillAndReapOnDrop(Some(child));

        // While `child` is alive in `pgid`, bounded probe must report `SurvivorsRemain { pgid }`.
        assert_eq!(
            verify_process_group_empty_bounded(pgid, Duration::from_millis(60)),
            ProcessGroupEmptyProbe::SurvivorsRemain { pgid }
        );

        // After killing and reaping `child`, `killpg(pgid, None)` returns `ESRCH` -> `VerifiedEmpty`.
        if let Some(mut child) = child_guard.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        assert_eq!(
            verify_process_group_empty_bounded(pgid, Duration::from_millis(250)),
            ProcessGroupEmptyProbe::VerifiedEmpty
        );
    }

    #[cfg(windows)]
    mod windows_job_tests {
        use super::*;
        use std::ffi::c_void;

        const SYNCHRONIZE: u32 = 0x0010_0000;
        const WAIT_OBJECT_0: u32 = 0;

        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(
                desired_access: u32,
                inherit_handle: i32,
                process_id: u32,
            ) -> *mut c_void;
            fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
            fn CloseHandle(object: *mut c_void) -> i32;
        }

        fn win_pid_is_running(pid: u32) -> bool {
            if pid == 0 {
                return false;
            }
            let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
            if handle.is_null() {
                // ERROR_ACCESS_DENIED (5) means still alive under higher privilege;
                // ERROR_INVALID_PARAMETER (87) means gone from the process table.
                return std::io::Error::last_os_error().raw_os_error() == Some(5);
            }
            let wait_rc = unsafe { WaitForSingleObject(handle, 0) };
            unsafe {
                let _ = CloseHandle(handle);
            }
            wait_rc != WAIT_OBJECT_0
        }

        async fn win_all_gone(pids: &[u32]) -> bool {
            for _ in 0..150 {
                if pids.iter().all(|&pid| !win_pid_is_running(pid)) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            false
        }

        async fn win_wait_for_pidfile(
            path: &std::path::Path,
            deadline: std::time::Instant,
        ) -> Option<u32> {
            loop {
                if let Some(pid) = std::fs::read_to_string(path)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .filter(|&p| p != 0)
                {
                    return Some(pid);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }

        fn win_forking_powershell_command(
            dir: &std::path::Path,
            name: &str,
        ) -> (
            tokio::process::Command,
            std::path::PathBuf,
            std::path::PathBuf,
        ) {
            let pidfile = dir.join(format!("{name}.pid"));
            let grand_pidfile = dir.join(format!("{name}.grand.pid"));
            let script = format!(
                "$psi = New-Object System.Diagnostics.ProcessStartInfo('ping.exe', '-n 60 127.0.0.1'); \
                 $psi.UseShellExecute = $false; \
                 $psi.CreateNoWindow = $true; \
                 $p = [System.Diagnostics.Process]::Start($psi); \
                 [System.IO.File]::WriteAllText('{}', \"$PID\"); \
                 [System.IO.File]::WriteAllText('{}', \"$($p.Id)\"); \
                 $p.WaitForExit()",
                pidfile.display().to_string().replace('\'', "''"),
                grand_pidfile.display().to_string().replace('\'', "''"),
            );
            let mut cmd = tokio::process::Command::new("powershell.exe");
            cmd.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ]);
            cmd.current_dir(dir);
            (cmd, pidfile, grand_pidfile)
        }

        #[tokio::test]
        async fn windows_output_in_process_group_drop_kills_grandchild() {
            let dir = tempfile::tempdir().unwrap();
            let (mut cmd, pidfile, grand_pidfile) =
                win_forking_powershell_command(dir.path(), "drop_tree");
            let mut fut = Box::pin(output_in_process_group(&mut cmd));
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            let (child_pid, grand_pid) = tokio::select! {
                pids = async {
                    (
                        win_wait_for_pidfile(&pidfile, deadline).await,
                        win_wait_for_pidfile(&grand_pidfile, deadline).await,
                    )
                } => (
                    pids.0.expect("child pid recorded"),
                    pids.1.expect("grandchild pid recorded"),
                ),
                _ = &mut fut => panic!("powershell finished before drop cancellation"),
            };
            drop(fut);
            assert!(
                win_all_gone(&[child_pid, grand_pid]).await,
                "dropping output_in_process_group on Windows must terminate both child {child_pid} and grandchild {grand_pid} via Job Object"
            );
        }

        #[tokio::test]
        async fn windows_output_in_process_group_timeout_kills_grandchild() {
            let dir = tempfile::tempdir().unwrap();
            let (mut cmd, pidfile, grand_pidfile) =
                win_forking_powershell_command(dir.path(), "timeout_tree");
            let mut fut = Box::pin(output_in_process_group(&mut cmd));
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            let (child_pid, grand_pid) = tokio::select! {
                pids = async {
                    (
                        win_wait_for_pidfile(&pidfile, deadline).await,
                        win_wait_for_pidfile(&grand_pidfile, deadline).await,
                    )
                } => (
                    pids.0.expect("child pid recorded"),
                    pids.1.expect("grandchild pid recorded"),
                ),
                _ = &mut fut => panic!("powershell finished before timeout"),
            };
            let res = tokio::time::timeout(Duration::from_millis(200), fut).await;
            assert!(res.is_err(), "hung powershell tree must time out");
            assert!(
                win_all_gone(&[child_pid, grand_pid]).await,
                "timed-out output_in_process_group on Windows must terminate both child {child_pid} and grandchild {grand_pid} via Job Object"
            );
        }

        #[tokio::test]
        async fn windows_run_command_bounded_kills_lingering_grandchild_and_reports_failure() {
            let dir = tempfile::tempdir().unwrap();
            let grand_pidfile = dir.path().join("linger.grand.pid");
            // Spawn `cmd.exe` child via `start /B ping.exe` so `ping.exe` inherits stdout/stderr
            // pipes and keeps them open after the direct `powershell.exe` child prints and exits.
            let script = format!(
                "$p = Start-Process -FilePath 'ping.exe' -ArgumentList '-n','30','127.0.0.1' -NoNewWindow -PassThru; \
                 [System.IO.File]::WriteAllText('{}', \"$($p.Id)\"); \
                 Write-Output 'parent output'; \
                 exit 0",
                grand_pidfile.display().to_string().replace('\'', "''"),
            );
            let mut cmd = tokio::process::Command::new("powershell.exe");
            cmd.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ]);
            cmd.current_dir(dir.path());

            let output = run_command_bounded(cmd, Duration::from_secs(30), 10_000)
                .await
                .expect("run_command_bounded should kill lingering Windows descendant");
            let grand_pid = win_wait_for_pidfile(
                &grand_pidfile,
                std::time::Instant::now() + Duration::from_secs(2),
            )
            .await
            .expect("grandchild pid recorded");

            assert!(
                output.killed_descendants,
                "lingering Windows grandchild must be reported as killed_descendants"
            );
            assert!(!output.success());
            assert_eq!(output.exit_code(), Some(-1));
            assert!(String::from_utf8_lossy(&output.stdout).contains("parent output"));
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("[process_guard] Process group had lingering descendant"),
                "stderr must include lingering descendant diagnostic"
            );
            assert!(
                win_all_gone(&[grand_pid]).await,
                "lingering grandchild {grand_pid} must be terminated by Windows Job Object"
            );
        }

        #[test]
        fn windows_disarm_clears_kill_on_job_close() {
            struct ReapPingGuard(Option<std::process::Child>);
            impl Drop for ReapPingGuard {
                fn drop(&mut self) {
                    if let Some(mut c) = self.0.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                }
            }

            let child = std::process::Command::new("ping.exe")
                .args(["-n", "30", "127.0.0.1"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn ping.exe");
            let pid = child.id();
            let mut guard = ProcessGroupGuard::from_std_child(&child);
            let _cleanup = ReapPingGuard(Some(child));

            guard.disarm();
            drop(guard);
            assert!(
                win_pid_is_running(pid),
                "disarmed ProcessGroupGuard must clear JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE before closing job handle"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn valid_child_pgid_rejects_zero_init_and_i32_overflow() {
        assert_eq!(valid_child_pgid(0), None);
        assert_eq!(valid_child_pgid(1), None);
        assert_eq!(valid_child_pgid((i32::MAX as u32) + 1), None);
        assert_eq!(valid_child_pgid(u32::MAX), None);
        assert_eq!(valid_child_pgid(2), Some(nix::unistd::Pid::from_raw(2)));
        assert_eq!(
            valid_child_pgid(i32::MAX as u32),
            Some(nix::unistd::Pid::from_raw(i32::MAX))
        );
        assert_eq!(
            verify_process_group_empty_bounded(0, Duration::from_millis(10)),
            ProcessGroupEmptyProbe::Unverified
        );
        assert_eq!(
            verify_process_group_empty_bounded(1, Duration::from_millis(10)),
            ProcessGroupEmptyProbe::Unverified
        );
        assert_eq!(
            verify_process_group_empty_bounded(u32::MAX, Duration::from_millis(10)),
            ProcessGroupEmptyProbe::Unverified
        );
    }
}
