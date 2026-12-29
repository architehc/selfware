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

/// Explicit process-tree containment state recorded by [`ProcessGroupGuard`]
/// (`AGENTS.md` Rule 3, `P1.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobContainmentState {
    /// Process-tree containment is verified:
    /// - Unix: dedicated process group (`pgid > 1`) signalable via `killpg`.
    /// - Windows: root process and any pre-existing descendants are attached to an
    ///   anonymous `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object.
    Verified,
    /// The child had already exited before guard attachment ran, and zero live
    /// unattached descendants existed.
    ExitedBeforeAttach,
    /// Degraded single-process mode (e.g. missing/invalid `pgid` or unsupported OS).
    /// Not verified for live descendant containment.
    DegradedSingleProcess { reason: String },
    /// Fail-closed state: Windows Job Object creation, root `AssignProcessToJobObject`,
    /// or Toolhelp32 descendant sweep/attachment failed while a process was still alive.
    /// The guard immediately terminated the child and discovered descendants so the
    /// uncontained tree cannot continue executing.
    FailedClosed { reason: String },
}

impl JobContainmentState {
    /// Returns `true` when live tree containment succeeded (`Verified`) or the child
    /// had already exited cleanly with zero live unattached descendants (`ExitedBeforeAttach`).
    pub const fn is_verified(&self) -> bool {
        matches!(self, Self::Verified | Self::ExitedBeforeAttach)
    }

    /// Failure reason when containment is not verified (`FailedClosed` or `DegradedSingleProcess`).
    pub fn failure_reason(&self) -> Option<&str> {
        match self {
            Self::Verified | Self::ExitedBeforeAttach => None,
            Self::DegradedSingleProcess { reason } | Self::FailedClosed { reason } => {
                Some(reason.as_str())
            }
        }
    }
}

/// Tri-state active-process accounting snapshot for a guarded Windows Job Object (`P1.1`).
///
/// `Unknown` (for example when `QueryInformationJobObject` fails) is never treated as
/// `Empty`: post-exit checks terminate the tree and refuse to disarm on both `Active`
/// and `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobActiveState {
    /// Verified zero active processes remain in the job (`ActiveProcesses == 0`).
    Empty,
    /// One or more active processes remain in the job (`ActiveProcesses == n`, `n > 0`).
    Active(u32),
    /// Job accounting could not be verified (`QueryInformationJobObject` failed).
    Unknown,
}

impl JobActiveState {
    /// Convert an optional `QueryInformationJobObject` active-process count into a
    /// fail-closed tri-state [`JobActiveState`].
    #[inline]
    pub const fn from_raw_count(count: Option<u32>) -> Self {
        match count {
            Some(0) => Self::Empty,
            Some(n) => Self::Active(n),
            None => Self::Unknown,
        }
    }

    /// Returns `true` strictly when the job was positively verified empty (`Empty`).
    #[inline]
    pub const fn is_verified_empty(self) -> bool {
        matches!(self, Self::Empty)
    }
}

#[cfg(any(windows, test))]
pub(crate) mod containment_machine {
    use super::JobContainmentState;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum RootHandleLookup<P> {
        /// Open OS process handle (`Child` raw handle or `OpenProcess` handle).
        Opened(P),
        /// Target process had already exited before handle acquisition.
        AlreadyExited,
        /// Target process is still alive (e.g. `ERROR_ACCESS_DENIED`) and could not be opened.
        AccessDeniedWhileAlive,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum DescendantAttachStatus {
        /// Descendant already belongs to this Job Object (`IsProcessInJob == TRUE`).
        AlreadyInJob,
        /// Descendant was newly attached via `AssignProcessToJobObject`.
        Assigned,
        /// Descendant exited before or during open/assignment.
        Exited,
        /// Descendant remained alive and could not be opened or attached to the Job Object.
        FailedWhileAlive,
    }

    pub(crate) trait ContainmentBackend {
        type Job;
        type ProcHandle;

        fn acquire_root_handle(
            &mut self,
            root_pid: Option<u32>,
        ) -> RootHandleLookup<Self::ProcHandle>;
        fn create_kill_on_close_job(&mut self) -> Option<Self::Job>;
        fn assign_root_to_job(&mut self, job: &Self::Job, root: &Self::ProcHandle) -> bool;
        fn is_root_alive(&mut self, root: &Self::ProcHandle) -> bool;
        fn snapshot_descendants(&mut self, root_pid: u32) -> Option<Vec<u32>>;
        fn attach_descendant(&mut self, job: &Self::Job, pid: u32) -> DescendantAttachStatus;
        fn terminate_root(&mut self, root: &Self::ProcHandle);
        fn terminate_pid(&mut self, pid: u32);
        fn terminate_job(&mut self, job: &Self::Job);
    }

    /// Platform-agnostic fail-closed Windows Job Object attachment state machine (`P1.4`).
    ///
    /// Guarantees that if Job Object creation, root assignment, Toolhelp32 snapshot,
    /// or any descendant assignment fails while the child or any descendant is still
    /// alive, the root and all discovered descendants are immediately terminated and
    /// [`JobContainmentState::FailedClosed`] is returned.
    pub(crate) fn attach_child_with_backend<B: ContainmentBackend>(
        backend: &mut B,
        root_pid: Option<u32>,
    ) -> (Option<B::Job>, JobContainmentState) {
        let valid_pid = root_pid.filter(|&p| p != 0);
        match backend.acquire_root_handle(valid_pid) {
            RootHandleLookup::AccessDeniedWhileAlive => {
                if let Some(pid) = valid_pid {
                    if let Some(descendants) = backend.snapshot_descendants(pid) {
                        for d in descendants {
                            backend.terminate_pid(d);
                        }
                    }
                    backend.terminate_pid(pid);
                }
                (
                    None,
                    JobContainmentState::FailedClosed {
                        reason: format!(
                            "failed to open live child process (pid={valid_pid:?}) for Windows Job Object containment"
                        ),
                    },
                )
            }
            RootHandleLookup::AlreadyExited => {
                let Some(pid) = valid_pid else {
                    return (None, JobContainmentState::ExitedBeforeAttach);
                };
                let Some(descendants) = backend.snapshot_descendants(pid) else {
                    return (
                        None,
                        JobContainmentState::FailedClosed {
                            reason: "Toolhelp32 descendant snapshot failed after early child exit"
                                .to_string(),
                        },
                    );
                };
                if descendants.is_empty() {
                    return (None, JobContainmentState::ExitedBeforeAttach);
                }
                let Some(job) = backend.create_kill_on_close_job() else {
                    for &d in &descendants {
                        backend.terminate_pid(d);
                    }
                    return (
                        None,
                        JobContainmentState::FailedClosed {
                            reason: "failed to create KILL_ON_JOB_CLOSE Windows Job Object for surviving descendants; terminated descendants".to_string(),
                        },
                    );
                };
                let mut contained = 0usize;
                let mut failed_pid: Option<u32> = None;
                for &d in &descendants {
                    match backend.attach_descendant(&job, d) {
                        DescendantAttachStatus::AlreadyInJob | DescendantAttachStatus::Assigned => {
                            contained += 1;
                        }
                        DescendantAttachStatus::Exited => {}
                        DescendantAttachStatus::FailedWhileAlive => {
                            if failed_pid.is_none() {
                                failed_pid = Some(d);
                            }
                            backend.terminate_pid(d);
                        }
                    }
                }
                if let Some(bad_pid) = failed_pid {
                    for &d in &descendants {
                        backend.terminate_pid(d);
                    }
                    backend.terminate_job(&job);
                    return (
                        None,
                        JobContainmentState::FailedClosed {
                            reason: format!(
                                "failed to attach surviving descendant pid={bad_pid} to Windows Job Object; terminated descendant tree"
                            ),
                        },
                    );
                }
                if contained > 0 {
                    (Some(job), JobContainmentState::Verified)
                } else {
                    (None, JobContainmentState::ExitedBeforeAttach)
                }
            }
            RootHandleLookup::Opened(root_handle) => {
                let Some(job) = backend.create_kill_on_close_job() else {
                    let root_alive = backend.is_root_alive(&root_handle);
                    let descendants = valid_pid.and_then(|p| backend.snapshot_descendants(p));
                    let has_or_unknown_descendants = match valid_pid {
                        Some(_) => descendants.as_ref().is_none_or(|d| !d.is_empty()),
                        None => false,
                    };
                    if root_alive || has_or_unknown_descendants {
                        backend.terminate_root(&root_handle);
                        if let Some(ds) = descendants {
                            for d in ds {
                                backend.terminate_pid(d);
                            }
                        }
                        if let Some(pid) = valid_pid {
                            backend.terminate_pid(pid);
                        }
                        return (
                            None,
                            JobContainmentState::FailedClosed {
                                reason: "failed to create KILL_ON_JOB_CLOSE Windows Job Object; terminated spawned child tree".to_string(),
                            },
                        );
                    }
                    return (None, JobContainmentState::ExitedBeforeAttach);
                };

                let root_assigned = backend.assign_root_to_job(&job, &root_handle);
                if !root_assigned && backend.is_root_alive(&root_handle) {
                    backend.terminate_root(&root_handle);
                    if let Some(pid) = valid_pid {
                        if let Some(ds) = backend.snapshot_descendants(pid) {
                            for d in ds {
                                backend.terminate_pid(d);
                            }
                        }
                        backend.terminate_pid(pid);
                    }
                    backend.terminate_job(&job);
                    return (
                        None,
                        JobContainmentState::FailedClosed {
                            reason: "AssignProcessToJobObject failed on live child process; terminated spawned child tree".to_string(),
                        },
                    );
                }

                if let Some(pid) = valid_pid {
                    let Some(descendants) = backend.snapshot_descendants(pid) else {
                        backend.terminate_root(&root_handle);
                        backend.terminate_pid(pid);
                        backend.terminate_job(&job);
                        return (
                            None,
                            JobContainmentState::FailedClosed {
                                reason: "Toolhelp32 descendant snapshot failed during Windows Job Object containment; terminated child".to_string(),
                            },
                        );
                    };

                    let mut contained_descendants = 0usize;
                    let mut failed_descendant: Option<u32> = None;
                    for &d in &descendants {
                        match backend.attach_descendant(&job, d) {
                            DescendantAttachStatus::AlreadyInJob
                            | DescendantAttachStatus::Assigned => {
                                contained_descendants += 1;
                            }
                            DescendantAttachStatus::Exited => {}
                            DescendantAttachStatus::FailedWhileAlive => {
                                if failed_descendant.is_none() {
                                    failed_descendant = Some(d);
                                }
                                backend.terminate_pid(d);
                            }
                        }
                    }

                    if let Some(bad_pid) = failed_descendant {
                        backend.terminate_root(&root_handle);
                        for &d in &descendants {
                            backend.terminate_pid(d);
                        }
                        backend.terminate_job(&job);
                        return (
                            None,
                            JobContainmentState::FailedClosed {
                                reason: format!(
                                    "failed to attach live descendant pid={bad_pid} to Windows Job Object; terminated spawned process tree"
                                ),
                            },
                        );
                    }

                    if root_assigned || contained_descendants > 0 {
                        (Some(job), JobContainmentState::Verified)
                    } else {
                        (None, JobContainmentState::ExitedBeforeAttach)
                    }
                } else if root_assigned {
                    (Some(job), JobContainmentState::Verified)
                } else {
                    (None, JobContainmentState::ExitedBeforeAttach)
                }
            }
        }
    }
}

#[cfg(windows)]
mod win_job {
    use super::containment_machine::{
        attach_child_with_backend, ContainmentBackend, DescendantAttachStatus, RootHandleLookup,
    };
    use super::JobContainmentState;
    use std::collections::{HashSet, VecDeque};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Weak};

    pub(crate) const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION_CLASS: i32 = 1;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const THREAD_SUSPEND_RESUME: u32 = 0x0002;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

    /// RAII wrapper around an owned Win32 kernel `HANDLE` (`P3.2`).
    ///
    /// Guarantees `CloseHandle` runs on every return path (including `?` early returns),
    /// making Win32 handle leaks structurally impossible.
    pub(crate) struct OwnedHandle(*mut c_void);

    // SAFETY: Win32 kernel handles (`HANDLE`) are thread-safe OS descriptors that can
    // be transferred across threads and closed via `CloseHandle` from any thread.
    unsafe impl Send for OwnedHandle {}
    unsafe impl Sync for OwnedHandle {}

    impl OwnedHandle {
        #[inline]
        pub(crate) fn from_raw(raw: *mut c_void) -> Option<Self> {
            if raw.is_null() || raw == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(Self(raw))
            }
        }

        #[inline]
        pub(crate) fn as_raw(&self) -> *mut c_void {
            self.0
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub(crate) enum Win32RootHandle {
        Borrowed(*mut c_void),
        Owned(OwnedHandle),
    }

    impl Win32RootHandle {
        #[inline]
        fn as_raw(&self) -> *mut c_void {
            match self {
                Self::Borrowed(raw) => *raw,
                Self::Owned(h) => h.as_raw(),
            }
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

    #[repr(C)]
    struct ThreadEntry32 {
        dw_size: u32,
        cnt_usage: u32,
        th32_thread_id: u32,
        th32_owner_process_id: u32,
        tp_base_pri: i32,
        tp_delta_pri: i32,
        dw_flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct JobObjectBasicAccountingInformation {
        total_user_time: i64,
        total_kernel_time: i64,
        this_period_total_user_time: i64,
        this_period_total_kernel_time: i64,
        total_page_fault_count: u32,
        total_processes: u32,
        active_processes: u32,
        total_terminated_processes: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    impl FileTime {
        #[inline]
        const fn to_u64(self) -> u64 {
            ((self.dw_high_date_time as u64) << 32) | (self.dw_low_date_time as u64)
        }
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
        fn QueryInformationJobObject(
            job: *mut c_void,
            info_class: i32,
            info: *mut c_void,
            info_length: u32,
            return_length: *mut u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn IsProcessInJob(
            process_handle: *mut c_void,
            job_handle: *mut c_void,
            result: *mut i32,
        ) -> i32;
        fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
        fn TerminateProcess(process_handle: *mut c_void, exit_code: u32) -> i32;
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation_time: *mut FileTime,
            exit_time: *mut FileTime,
            kernel_time: *mut FileTime,
            user_time: *mut FileTime,
        ) -> i32;
        fn OpenThread(desired_access: u32, inherit_handle: i32, thread_id: u32) -> *mut c_void;
        fn ResumeThread(thread: *mut c_void) -> u32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn CreateToolhelp32Snapshot(flags: u32, th32_process_id: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn Thread32First(snapshot: *mut c_void, lpte: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snapshot: *mut c_void, lpte: *mut ThreadEntry32) -> i32;
        fn CloseHandle(object: *mut c_void) -> i32;
    }

    pub(crate) struct WindowsJobInner {
        handle: OwnedHandle,
        disarmed: AtomicBool,
    }

    impl Drop for WindowsJobInner {
        fn drop(&mut self) {
            if !self.disarmed.load(Ordering::Acquire) {
                // Best-effort explicit termination in addition to the kernel's
                // `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` teardown when `OwnedHandle`
                // releases the final handle reference on drop.
                unsafe {
                    let _ = TerminateJobObject(self.handle.as_raw(), 1);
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
                        let _ = TerminateJobObject(inner.handle.as_raw(), 1);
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

    fn create_kill_on_close_job() -> Option<OwnedHandle> {
        let job =
            OwnedHandle::from_raw(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })?;
        if !set_job_limit_flags(job.as_raw(), JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) {
            return None;
        }
        Some(job)
    }

    fn open_process_for_job(pid: u32) -> Option<OwnedHandle> {
        if pid == 0 {
            return None;
        }
        for access in [
            PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
            PROCESS_SET_QUOTA | PROCESS_TERMINATE | SYNCHRONIZE,
            PROCESS_SET_QUOTA | PROCESS_TERMINATE,
        ] {
            if let Some(h) = OwnedHandle::from_raw(unsafe { OpenProcess(access, 0, pid) }) {
                return Some(h);
            }
        }
        None
    }

    fn is_handle_alive(handle: *mut c_void, fallback_pid: Option<u32>) -> bool {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return fallback_pid.is_some_and(is_pid_alive_windows);
        }
        let wait_rc = unsafe { WaitForSingleObject(handle, 0) };
        if wait_rc == WAIT_OBJECT_0 {
            false
        } else if wait_rc == WAIT_TIMEOUT {
            true
        } else {
            fallback_pid.map_or(true, is_pid_alive_windows)
        }
    }

    fn is_process_in_specific_job(proc_handle: *mut c_void, job_handle: *mut c_void) -> bool {
        let mut in_job: i32 = 0;
        let ok = unsafe { IsProcessInJob(proc_handle, job_handle, &mut in_job) };
        ok != 0 && in_job != 0
    }

    fn query_process_creation_time(pid: u32, known_handle: Option<*mut c_void>) -> Option<u64> {
        if let Some(raw) = known_handle.filter(|&h| !h.is_null() && h != INVALID_HANDLE_VALUE) {
            let mut create = FileTime::default();
            let mut exit = FileTime::default();
            let mut kernel = FileTime::default();
            let mut user = FileTime::default();
            if unsafe { GetProcessTimes(raw, &mut create, &mut exit, &mut kernel, &mut user) } != 0
            {
                return Some(create.to_u64());
            }
        }
        if pid == 0 {
            return None;
        }
        let handle = OwnedHandle::from_raw(unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
        })?;
        let mut create = FileTime::default();
        let mut exit = FileTime::default();
        let mut kernel = FileTime::default();
        let mut user = FileTime::default();
        if unsafe {
            GetProcessTimes(
                handle.as_raw(),
                &mut create,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } != 0
        {
            Some(create.to_u64())
        } else {
            None
        }
    }

    /// Enumerate all current causal descendant PIDs rooted at `root_pid` via Toolhelp32 BFS.
    ///
    /// Filters out stale `th32ParentProcessId` collisions from Windows PID reuse by
    /// verifying `CreationTime(child) >= CreationTime(parent)` via `GetProcessTimes`.
    fn snapshot_descendant_pids(
        root_pid: u32,
        known_root_handle: Option<*mut c_void>,
    ) -> Option<Vec<u32>> {
        if root_pid == 0 {
            return Some(Vec::new());
        }
        let snapshot =
            OwnedHandle::from_raw(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;

        let mut edges: Vec<(u32, u32)> = Vec::new();
        // SAFETY: `ProcessEntry32W` is `#[repr(C)]` POD; `dw_size` is initialized
        // before calling `Process32FirstW`.
        let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;

        if unsafe { Process32FirstW(snapshot.as_raw(), &mut entry) } != 0 {
            loop {
                if entry.th32_process_id != 0 {
                    edges.push((entry.th32_parent_process_id, entry.th32_process_id));
                }
                if unsafe { Process32NextW(snapshot.as_raw(), &mut entry) } == 0 {
                    break;
                }
            }
        }
        drop(snapshot);

        let mut creation_times = std::collections::HashMap::<u32, Option<u64>>::new();
        creation_times.insert(
            root_pid,
            query_process_creation_time(root_pid, known_root_handle),
        );

        let mut visited: HashSet<u32> = HashSet::new();
        visited.insert(root_pid);
        let mut queue: VecDeque<u32> = VecDeque::new();
        queue.push_back(root_pid);
        let mut descendants = Vec::new();

        while let Some(parent) = queue.pop_front() {
            let parent_ctime = *creation_times
                .entry(parent)
                .or_insert_with(|| query_process_creation_time(parent, None));
            for &(ppid, cpid) in &edges {
                if ppid != parent || cpid == parent || cpid == root_pid {
                    continue;
                }
                let child_ctime = *creation_times
                    .entry(cpid)
                    .or_insert_with(|| query_process_creation_time(cpid, None));
                // Windows never clears `InheritedFromUniqueProcessId` when an older parent
                // exits; if `cpid` was created before `parent`, `parent`'s PID was recycled
                // and `cpid` is an unrelated pre-existing process.
                if let (Some(p_ct), Some(c_ct)) = (parent_ctime, child_ctime) {
                    if c_ct < p_ct {
                        continue;
                    }
                }
                if visited.insert(cpid) {
                    queue.push_back(cpid);
                    descendants.push(cpid);
                }
            }
        }
        Some(descendants)
    }

    fn terminate_pid_best_effort(pid: u32) {
        if pid == 0 {
            return;
        }
        if let Some(handle) =
            OwnedHandle::from_raw(unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) })
        {
            unsafe {
                let _ = TerminateProcess(handle.as_raw(), 1);
            }
        }
    }

    struct Win32ContainmentBackend {
        raw_root_handle: Option<*mut c_void>,
        root_pid: Option<u32>,
    }

    impl ContainmentBackend for Win32ContainmentBackend {
        type Job = OwnedHandle;
        type ProcHandle = Win32RootHandle;

        fn acquire_root_handle(
            &mut self,
            root_pid: Option<u32>,
        ) -> RootHandleLookup<Self::ProcHandle> {
            if let Some(raw) = self
                .raw_root_handle
                .filter(|&h| !h.is_null() && h != INVALID_HANDLE_VALUE)
            {
                return RootHandleLookup::Opened(Win32RootHandle::Borrowed(raw));
            }
            let Some(pid) = root_pid.filter(|&p| p != 0) else {
                return RootHandleLookup::AlreadyExited;
            };
            match open_process_for_job(pid) {
                Some(owned) => RootHandleLookup::Opened(Win32RootHandle::Owned(owned)),
                None => {
                    if unsafe { GetLastError() } == ERROR_ACCESS_DENIED || is_pid_alive_windows(pid)
                    {
                        RootHandleLookup::AccessDeniedWhileAlive
                    } else {
                        RootHandleLookup::AlreadyExited
                    }
                }
            }
        }

        fn create_kill_on_close_job(&mut self) -> Option<Self::Job> {
            create_kill_on_close_job()
        }

        fn assign_root_to_job(&mut self, job: &Self::Job, root: &Self::ProcHandle) -> bool {
            if is_process_in_specific_job(root.as_raw(), job.as_raw()) {
                return true;
            }
            let assigned = unsafe { AssignProcessToJobObject(job.as_raw(), root.as_raw()) } != 0;
            assigned || is_process_in_specific_job(root.as_raw(), job.as_raw())
        }

        fn is_root_alive(&mut self, root: &Self::ProcHandle) -> bool {
            is_handle_alive(root.as_raw(), self.root_pid)
        }

        fn snapshot_descendants(&mut self, root_pid: u32) -> Option<Vec<u32>> {
            let known = if self.root_pid == Some(root_pid) {
                self.raw_root_handle
            } else {
                None
            };
            snapshot_descendant_pids(root_pid, known)
        }

        fn attach_descendant(&mut self, job: &Self::Job, pid: u32) -> DescendantAttachStatus {
            let Some(proc_handle) = open_process_for_job(pid) else {
                return if unsafe { GetLastError() } == ERROR_ACCESS_DENIED
                    || is_pid_alive_windows(pid)
                {
                    DescendantAttachStatus::FailedWhileAlive
                } else {
                    DescendantAttachStatus::Exited
                };
            };
            if is_process_in_specific_job(proc_handle.as_raw(), job.as_raw()) {
                return DescendantAttachStatus::AlreadyInJob;
            }
            if unsafe { AssignProcessToJobObject(job.as_raw(), proc_handle.as_raw()) } != 0
                || is_process_in_specific_job(proc_handle.as_raw(), job.as_raw())
            {
                return DescendantAttachStatus::Assigned;
            }
            // If a short-lived descendant entered kernel exit concurrently (`AssignProcessToJobObject`
            // fails with `ERROR_ACCESS_DENIED`), allow up to 25ms for handle rundown before
            // classifying as `FailedWhileAlive`.
            let wait_rc = unsafe { WaitForSingleObject(proc_handle.as_raw(), 25) };
            if wait_rc == WAIT_OBJECT_0 || !is_handle_alive(proc_handle.as_raw(), Some(pid)) {
                DescendantAttachStatus::Exited
            } else {
                unsafe {
                    let _ = TerminateProcess(proc_handle.as_raw(), 1);
                }
                DescendantAttachStatus::FailedWhileAlive
            }
        }

        fn terminate_root(&mut self, root: &Self::ProcHandle) {
            unsafe {
                let _ = TerminateProcess(root.as_raw(), 1);
            }
        }

        fn terminate_pid(&mut self, pid: u32) {
            terminate_pid_best_effort(pid);
        }

        fn terminate_job(&mut self, job: &Self::Job) {
            unsafe {
                let _ = TerminateJobObject(job.as_raw(), 1);
            }
        }
    }

    /// Resume all suspended threads belonging to `pid` after attaching a
    /// `CREATE_SUSPENDED` child to its Windows Job Object (`P1.4`).
    pub(crate) fn resume_suspended_process_threads(pid: u32) -> std::io::Result<()> {
        if pid == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot resume threads for pid 0",
            ));
        }
        let snapshot =
            OwnedHandle::from_raw(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })
                .ok_or_else(std::io::Error::last_os_error)?;

        let mut entry: ThreadEntry32 = unsafe { std::mem::zeroed() };
        entry.dw_size = std::mem::size_of::<ThreadEntry32>() as u32;

        let mut thread_ids = Vec::new();
        if unsafe { Thread32First(snapshot.as_raw(), &mut entry) } != 0 {
            loop {
                if entry.th32_owner_process_id == pid && entry.th32_thread_id != 0 {
                    thread_ids.push(entry.th32_thread_id);
                }
                if unsafe { Thread32Next(snapshot.as_raw(), &mut entry) } == 0 {
                    break;
                }
            }
        }
        drop(snapshot);

        if thread_ids.is_empty() {
            return Err(std::io::Error::other(format!(
                "no suspended primary thread found for spawned child pid={pid}"
            )));
        }

        for tid in thread_ids {
            let thread_handle =
                OwnedHandle::from_raw(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, tid) })
                    .ok_or_else(std::io::Error::last_os_error)?;
            let prev_suspend = unsafe { ResumeThread(thread_handle.as_raw()) };
            if prev_suspend == u32::MAX {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    impl WindowsJob {
        pub(crate) fn attach_raw_handle_fail_closed(
            process_handle: *mut c_void,
            root_pid: Option<u32>,
        ) -> (Option<Self>, JobContainmentState) {
            let mut backend = Win32ContainmentBackend {
                raw_root_handle: Some(process_handle),
                root_pid,
            };
            let (job_opt, state) = attach_child_with_backend(&mut backend, root_pid);
            (
                job_opt.map(|job| {
                    Self(Arc::new(WindowsJobInner {
                        handle: job,
                        disarmed: AtomicBool::new(false),
                    }))
                }),
                state,
            )
        }

        /// Attach a freshly `CREATE_SUSPENDED` process handle directly to a new
        /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object before instruction 0 (`P1.4`).
        pub(crate) fn attach_suspended_raw_handle_fail_closed(
            process_handle: *mut c_void,
        ) -> Result<Self, String> {
            if process_handle.is_null() || process_handle == INVALID_HANDLE_VALUE {
                return Err("suspended child exposed null/invalid raw process handle".to_string());
            }
            let Some(job) = create_kill_on_close_job() else {
                unsafe {
                    let _ = TerminateProcess(process_handle, 1);
                }
                return Err(
                    "failed to create KILL_ON_JOB_CLOSE Windows Job Object for suspended child"
                        .to_string(),
                );
            };
            let assigned = unsafe { AssignProcessToJobObject(job.as_raw(), process_handle) } != 0
                || is_process_in_specific_job(process_handle, job.as_raw());
            if !assigned {
                unsafe {
                    let _ = TerminateProcess(process_handle, 1);
                    let _ = TerminateJobObject(job.as_raw(), 1);
                }
                return Err(
                    "AssignProcessToJobObject failed on suspended child; terminated process"
                        .to_string(),
                );
            }
            Ok(Self(Arc::new(WindowsJobInner {
                handle: job,
                disarmed: AtomicBool::new(false),
            })))
        }

        pub(crate) fn from_pid_with_state(pid: u32) -> (Option<Self>, JobContainmentState) {
            if pid == 0 {
                return (
                    None,
                    JobContainmentState::DegradedSingleProcess {
                        reason: "cannot attach pid 0 to Windows Job Object".to_string(),
                    },
                );
            }
            let mut backend = Win32ContainmentBackend {
                raw_root_handle: None,
                root_pid: Some(pid),
            };
            let (job_opt, state) = attach_child_with_backend(&mut backend, Some(pid));
            (
                job_opt.map(|job| {
                    Self(Arc::new(WindowsJobInner {
                        handle: job,
                        disarmed: AtomicBool::new(false),
                    }))
                }),
                state,
            )
        }

        pub(crate) fn downgrade(&self) -> WindowsJobWeak {
            WindowsJobWeak(Arc::downgrade(&self.0))
        }

        pub(crate) fn terminate(&self) {
            unsafe {
                let _ = TerminateJobObject(self.0.handle.as_raw(), 1);
            }
        }

        pub(crate) fn active_processes(&self) -> Option<u32> {
            let raw = self.0.handle.as_raw();
            if raw.is_null() || raw == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut info = JobObjectBasicAccountingInformation::default();
            let mut ret_len = 0u32;
            let rc = unsafe {
                QueryInformationJobObject(
                    raw,
                    JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION_CLASS,
                    (&mut info as *mut JobObjectBasicAccountingInformation).cast::<c_void>(),
                    std::mem::size_of::<JobObjectBasicAccountingInformation>() as u32,
                    &mut ret_len,
                )
            };
            if rc != 0 {
                Some(info.active_processes)
            } else {
                None
            }
        }

        pub(crate) fn active_process_state(&self) -> super::JobActiveState {
            super::JobActiveState::from_raw_count(self.active_processes())
        }

        pub(crate) fn wait_until_empty(&self, timeout: std::time::Duration) -> bool {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                match self.active_process_state() {
                    super::JobActiveState::Empty => return true,
                    super::JobActiveState::Active(_) => {
                        if std::time::Instant::now() >= deadline {
                            return false;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    super::JobActiveState::Unknown => return false,
                }
            }
        }

        pub(crate) fn disarm(&self) {
            self.0.disarmed.store(true, Ordering::Release);
            let _ = set_job_limit_flags(self.0.handle.as_raw(), 0);
        }
    }

    /// Kernel-synchronized liveness check for `pid` on Windows using RAII
    /// [`OwnedHandle`] + zero-timeout `WaitForSingleObject` (`P1.7`, `P3.2`).
    pub(crate) fn is_pid_alive_windows(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let handle = OwnedHandle::from_raw(unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid)
        })
        .or_else(|| OwnedHandle::from_raw(unsafe { OpenProcess(SYNCHRONIZE, 0, pid) }));
        let Some(handle) = handle else {
            return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        };
        let wait_rc = unsafe { WaitForSingleObject(handle.as_raw(), 0) };
        wait_rc != WAIT_OBJECT_0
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
/// Cross-platform background terminator handle allowing synchronous pipe-reader
/// threads to immediately terminate a Unix process group or Windows Job Object
/// on output-cap breach while respecting `reaped_lock` on Unix.
#[derive(Clone)]
pub(crate) struct ProcessGroupTerminator {
    #[cfg(unix)]
    pgid: Option<u32>,
    #[cfg(unix)]
    reaped_lock: std::sync::Arc<std::sync::Mutex<bool>>,
    #[cfg(windows)]
    win_job_weak: Option<win_job::WindowsJobWeak>,
}

impl ProcessGroupTerminator {
    pub(crate) fn terminate(&self) {
        #[cfg(unix)]
        {
            let reaped = self.reaped_lock.lock().unwrap_or_else(|e| e.into_inner());
            if !*reaped {
                if let Some(pg) = self.pgid.and_then(valid_child_pgid) {
                    use nix::sys::signal::{killpg, Signal};
                    let _ = killpg(pg, Signal::SIGKILL);
                }
            }
        }
        #[cfg(windows)]
        if let Some(ref job) = self.win_job_weak {
            job.terminate();
        }
    }
}

pub struct ProcessGroupGuard {
    pgid: Option<u32>,
    #[cfg(windows)]
    win_job: Option<win_job::WindowsJob>,
    containment: JobContainmentState,
    #[cfg(test)]
    simulated_active_job_processes: bool,
    #[cfg(test)]
    simulated_job_accounting_unknown: bool,
    #[cfg(test)]
    killed_for_test: bool,
    #[cfg(test)]
    disarmed_cleanly_for_test: bool,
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

#[cfg(unix)]
fn unix_containment_for_pgid(
    pgid: Option<u32>,
    allow_already_exited_none: bool,
) -> JobContainmentState {
    match pgid {
        Some(pid) if valid_child_pgid(pid).is_some() => JobContainmentState::Verified,
        None if allow_already_exited_none => JobContainmentState::ExitedBeforeAttach,
        other => JobContainmentState::DegradedSingleProcess {
            reason: format!("invalid or missing Unix process group id: {other:?}"),
        },
    }
}

impl ProcessGroupGuard {
    pub fn new(pgid: Option<u32>) -> Self {
        #[cfg(windows)]
        let (win_job, containment) = match pgid {
            Some(pid) => win_job::WindowsJob::from_pid_with_state(pid),
            None => (
                None,
                JobContainmentState::DegradedSingleProcess {
                    reason: "missing child PID for Windows Job Object containment".to_string(),
                },
            ),
        };
        #[cfg(unix)]
        let containment = unix_containment_for_pgid(pgid, false);
        #[cfg(not(any(unix, windows)))]
        let containment = JobContainmentState::DegradedSingleProcess {
            reason: "platform lacks process groups and job objects".to_string(),
        };
        Self {
            pgid,
            #[cfg(windows)]
            win_job,
            containment,
            #[cfg(test)]
            simulated_active_job_processes: false,
            #[cfg(test)]
            simulated_job_accounting_unknown: false,
            #[cfg(test)]
            killed_for_test: false,
            #[cfg(test)]
            disarmed_cleanly_for_test: false,
            armed: true,
        }
    }

    /// Construct a [`ProcessGroupGuard`] from a numeric PID (alias for `Self::new(Some(pid))`).
    /// Prefer [`Self::from_tokio_child`] or [`Self::from_std_child`] whenever a `Child` handle
    /// is available so Windows attaches the direct OS process `HANDLE` without a PID-reopen race.
    pub fn from_pid(pid: u32) -> Self {
        Self::new(Some(pid))
    }

    /// Construct a [`ProcessGroupGuard`] directly from a freshly spawned
    /// [`tokio::process::Child`], binding its raw OS process handle to a
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object on Windows without a PID
    /// lookup race (`P1.4`).
    pub fn from_tokio_child(child: &tokio::process::Child) -> Self {
        let pgid = child.id();
        #[cfg(windows)]
        let (win_job, containment) = match child.raw_handle() {
            Some(raw) => win_job::WindowsJob::attach_raw_handle_fail_closed(raw, pgid),
            None => match pgid {
                Some(pid) => win_job::WindowsJob::from_pid_with_state(pid),
                None => (None, JobContainmentState::ExitedBeforeAttach),
            },
        };
        #[cfg(unix)]
        let containment = unix_containment_for_pgid(pgid, true);
        #[cfg(not(any(unix, windows)))]
        let containment = JobContainmentState::DegradedSingleProcess {
            reason: "platform lacks process groups and job objects".to_string(),
        };
        Self {
            pgid,
            #[cfg(windows)]
            win_job,
            containment,
            #[cfg(test)]
            simulated_active_job_processes: false,
            #[cfg(test)]
            simulated_job_accounting_unknown: false,
            #[cfg(test)]
            killed_for_test: false,
            #[cfg(test)]
            disarmed_cleanly_for_test: false,
            armed: true,
        }
    }

    /// Fail-closed constructor from a freshly spawned [`tokio::process::Child`] (`P1.4`).
    ///
    /// If Windows Job Object containment (or Unix process-group setup) could not be
    /// verified while the child is alive, kills the child immediately and returns `Err`.
    pub fn try_from_tokio_child(child: &mut tokio::process::Child) -> std::io::Result<Self> {
        let mut guard = Self::from_tokio_child(child);
        if let Err(err) = guard.ensure_containment_or_kill() {
            let _ = child.start_kill();
            return Err(err);
        }
        Ok(guard)
    }

    /// Construct a [`ProcessGroupGuard`] directly from a freshly spawned
    /// [`std::process::Child`], binding its raw OS process handle to a
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object on Windows without a PID
    /// lookup race (`P1.4`).
    pub fn from_std_child(child: &std::process::Child) -> Self {
        let pgid = Some(child.id());
        #[cfg(windows)]
        let (win_job, containment) = {
            use std::os::windows::io::AsRawHandle;
            win_job::WindowsJob::attach_raw_handle_fail_closed(child.as_raw_handle(), pgid)
        };
        #[cfg(unix)]
        let containment = unix_containment_for_pgid(pgid, false);
        #[cfg(not(any(unix, windows)))]
        let containment = JobContainmentState::DegradedSingleProcess {
            reason: "platform lacks process groups and job objects".to_string(),
        };
        Self {
            pgid,
            #[cfg(windows)]
            win_job,
            containment,
            #[cfg(test)]
            simulated_active_job_processes: false,
            #[cfg(test)]
            simulated_job_accounting_unknown: false,
            #[cfg(test)]
            killed_for_test: false,
            #[cfg(test)]
            disarmed_cleanly_for_test: false,
            armed: true,
        }
    }

    /// Fail-closed constructor from a freshly spawned [`std::process::Child`] (`P1.4`).
    ///
    /// If Windows Job Object containment (or Unix process-group setup) could not be
    /// verified while the child is alive, terminates and reaps the child immediately.
    pub fn try_from_std_child(child: &mut std::process::Child) -> std::io::Result<Self> {
        let mut guard = Self::from_std_child(child);
        if let Err(err) = guard.ensure_containment_or_kill() {
            let _ = child.kill();
            let _ = wait_std_child_bounded(child, Duration::from_millis(250));
            return Err(err);
        }
        Ok(guard)
    }

    /// Inspect the recorded [`JobContainmentState`] for this guard (`P1.4`).
    pub fn containment_state(&self) -> &JobContainmentState {
        &self.containment
    }

    /// Returns `true` iff descendant containment is verified (or the child had already
    /// exited with zero surviving unattached descendants) (`P1.4`).
    pub fn is_containment_verified(&self) -> bool {
        self.containment.is_verified()
    }

    /// Verify containment or immediately kill the guarded process group / Job Object
    /// and fail closed with an explicit `std::io::Error` (`P1.4`).
    pub fn ensure_containment_or_kill(&mut self) -> std::io::Result<()> {
        if self.is_containment_verified() {
            return Ok(());
        }
        let reason = self
            .containment
            .failure_reason()
            .unwrap_or("unverified process containment")
            .to_string();
        self.kill();
        Err(std::io::Error::other(format!(
            "process tree containment failed closed: {reason}"
        )))
    }

    /// Inspect the current tri-state Windows Job Object active-process accounting
    /// (`Empty`, `Active(n)`, or `Unknown`) (`P1.1`).
    pub fn job_active_state(&self) -> JobActiveState {
        #[cfg(test)]
        {
            if self.simulated_job_accounting_unknown {
                return JobActiveState::Unknown;
            }
            if self.simulated_active_job_processes {
                return JobActiveState::Active(1);
            }
        }
        #[cfg(windows)]
        if let Some(ref job) = self.win_job {
            return job.active_process_state();
        }
        JobActiveState::Empty
    }

    /// Inspect the tri-state Windows Job Object active-process accounting after polling up
    /// to `grace` for normal kernel process-object rundown (`P1.1`).
    pub fn job_active_state_after_grace(&self, grace: Duration) -> JobActiveState {
        #[cfg(test)]
        {
            if self.simulated_job_accounting_unknown {
                return JobActiveState::Unknown;
            }
            if self.simulated_active_job_processes {
                return JobActiveState::Active(1);
            }
        }
        #[cfg(windows)]
        if let Some(ref job) = self.win_job {
            let initial = job.active_process_state();
            return match initial {
                JobActiveState::Empty => JobActiveState::Empty,
                JobActiveState::Unknown => JobActiveState::Unknown,
                JobActiveState::Active(_) => {
                    if job.wait_until_empty(grace) {
                        JobActiveState::Empty
                    } else {
                        match job.active_process_state() {
                            JobActiveState::Empty => JobActiveState::Empty,
                            other => other,
                        }
                    }
                }
            };
        }
        #[cfg(not(windows))]
        let _ = grace;
        JobActiveState::Empty
    }

    /// Returns `true` if the attached Windows Job Object currently reports one or more
    /// active processes (`JobActiveState::Active(_)`) OR if querying job accounting failed
    /// (`JobActiveState::Unknown` -> fail-closed `true`, `P1.3`).
    pub fn has_active_job_processes(&self) -> bool {
        !self.job_active_state().is_verified_empty()
    }

    /// Fast-path check for lingering active Windows Job Object processes after child exit:
    /// returns `false` immediately in 0ms if `job_active_state()` is `JobActiveState::Empty`,
    /// polls up to `grace` when `JobActiveState::Active(_)`, and fails closed (`true`) if any
    /// descendant remains OR if job accounting is `JobActiveState::Unknown` (`P1.3`).
    pub fn has_active_job_processes_after_grace(&self, grace: Duration) -> bool {
        !self.job_active_state_after_grace(grace).is_verified_empty()
    }

    /// Verify zero active processes remain in the attached Windows Job Object after `grace`
    /// before disarming; if active descendants or unverified job accounting remain, terminate
    /// the entire process group / Job Object immediately and fail closed (`AGENTS.md` Rule 3).
    pub fn disarm_if_no_lingering_job_processes(&mut self, grace: Duration) -> std::io::Result<()> {
        if self.has_active_job_processes_after_grace(grace) {
            let _ = self.kill_and_wait_bounded(Duration::from_secs(1));
            self.kill();
            return Err(std::io::Error::other(
                "subprocess left lingering descendant processes or unverified job accounting after exit; process tree terminated",
            ));
        }
        self.disarm();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_simulated_active_job_processes_for_test(&mut self, active: bool) {
        self.simulated_active_job_processes = active;
    }

    #[cfg(test)]
    pub(crate) fn set_simulated_job_accounting_unknown_for_test(&mut self, unknown: bool) {
        self.simulated_job_accounting_unknown = unknown;
    }

    #[cfg(test)]
    pub(crate) fn was_killed_for_test(&self) -> bool {
        self.killed_for_test
    }

    #[cfg(test)]
    pub(crate) fn was_disarmed_cleanly_for_test(&self) -> bool {
        self.disarmed_cleanly_for_test
    }

    #[cfg(test)]
    pub(crate) fn set_containment_state_for_test(&mut self, state: JobContainmentState) {
        self.containment = state;
    }

    pub(crate) fn terminator(
        &self,
        reaped_lock: std::sync::Arc<std::sync::Mutex<bool>>,
    ) -> ProcessGroupTerminator {
        #[cfg(not(unix))]
        let _ = &reaped_lock;
        ProcessGroupTerminator {
            #[cfg(unix)]
            pgid: self.pgid,
            #[cfg(unix)]
            reaped_lock,
            #[cfg(windows)]
            win_job_weak: self.win_job.as_ref().map(win_job::WindowsJob::downgrade),
        }
    }

    /// Disarm the guard when the process and its drains have completed cleanly.
    pub fn disarm(&mut self) {
        #[cfg(test)]
        if self.armed && !self.killed_for_test {
            self.disarmed_cleanly_for_test = true;
        }
        self.armed = false;
        #[cfg(windows)]
        if let Some(job) = self.win_job.take() {
            job.disarm();
        }
    }

    /// Returns `true` while this guard is still armed (`Drop` will terminate the group/job).
    pub const fn is_armed(&self) -> bool {
        self.armed
    }

    /// Explicitly terminate the entire process group / Windows Job Object now and disarm.
    pub fn kill(&mut self) {
        #[cfg(test)]
        {
            self.killed_for_test = true;
            self.disarmed_cleanly_for_test = false;
        }
        if !self.armed {
            return;
        }
        self.kill_pg();
        self.armed = false;
    }

    /// Terminate the entire process group / Windows Job Object and wait up to
    /// `timeout` for kernel confirmation that zero descendant processes remain (`P1.7`).
    pub fn kill_and_wait_bounded(&mut self, timeout: Duration) -> bool {
        #[cfg(test)]
        {
            self.killed_for_test = true;
            self.disarmed_cleanly_for_test = false;
        }
        #[cfg(unix)]
        {
            let pgid = self.pgid;
            self.kill();
            match pgid {
                Some(pg) => verify_process_group_empty_bounded(pg, timeout).is_verified_empty(),
                None => true,
            }
        }
        #[cfg(windows)]
        {
            if !self.armed {
                return true;
            }
            self.armed = false;
            if let Some(job) = self.win_job.take() {
                job.terminate();
                let empty = job.wait_until_empty(timeout);
                drop(job);
                empty
            } else if let Some(pid) = self.pgid {
                wait_for_pids_exit_bounded(&[pid], timeout)
            } else {
                true
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = timeout;
            self.kill();
            true
        }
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

/// Spawn a synchronous [`std::process::Command`] with zero-window process-tree
/// containment (`P1.4`):
/// - **Windows**: Spawns with `CREATE_SUSPENDED` (`0x0000_0004`), attaches the
///   direct raw process `HANDLE` to a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
///   Job Object before instruction 0, and only then resumes the primary thread.
///   If job creation, assignment, or thread resumption fails, terminates and
///   reaps the child immediately (fail-closed).
/// - **Unix**: Configures `cmd.process_group(0)`, spawns (retrying transient
///   `ExecutableFileBusy`), and verifies `pgid > 1` fail-closed.
pub fn spawn_std_command_in_job_suspended(
    cmd: &mut std::process::Command,
) -> std::io::Result<(std::process::Child, ProcessGroupGuard)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(win_job::CREATE_SUSPENDED);
    }

    let mut attempt = 0u32;
    let mut child = loop {
        match cmd.spawn() {
            Ok(c) => break c,
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 10 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err),
        }
    };

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let pid = child.id();
        let job = match win_job::WindowsJob::attach_suspended_raw_handle_fail_closed(
            child.as_raw_handle(),
        ) {
            Ok(j) => j,
            Err(reason) => {
                let _ = child.kill();
                let _ = wait_std_child_bounded(&mut child, Duration::from_millis(250));
                return Err(std::io::Error::other(format!(
                    "process tree containment failed closed: {reason}"
                )));
            }
        };
        let mut guard = ProcessGroupGuard {
            pgid: Some(pid),
            win_job: Some(job),
            containment: JobContainmentState::Verified,
            #[cfg(test)]
            simulated_active_job_processes: false,
            #[cfg(test)]
            simulated_job_accounting_unknown: false,
            #[cfg(test)]
            killed_for_test: false,
            #[cfg(test)]
            disarmed_cleanly_for_test: false,
            armed: true,
        };
        if let Err(err) = win_job::resume_suspended_process_threads(pid) {
            guard.kill();
            let _ = child.kill();
            let _ = wait_std_child_bounded(&mut child, Duration::from_millis(250));
            return Err(std::io::Error::other(format!(
                "failed to resume CREATE_SUSPENDED child pid={pid} after job attach: {err}"
            )));
        }
        return Ok((child, guard));
    }

    #[cfg(not(windows))]
    {
        let guard = ProcessGroupGuard::try_from_std_child(&mut child)?;
        Ok((child, guard))
    }
}

/// Spawn an asynchronous [`tokio::process::Command`] with zero-window process-tree
/// containment (`P1.4`):
/// - **Windows**: Spawns with `CREATE_SUSPENDED` (`0x0000_0004`), attaches the
///   direct raw process `HANDLE` to a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job
///   Object before instruction 0, and only then resumes the primary thread.
///   Eliminates post-spawn descendant races and `th32ParentProcessId` collisions.
/// - **Unix**: Configures `cmd.process_group(0)` (when `configure_unix_pgroup` is
///   `true`), spawns (retrying transient `ExecutableFileBusy`), and verifies
///   `pgid > 1` fail-closed.
pub async fn spawn_tokio_command_in_job_suspended(
    cmd: &mut tokio::process::Command,
) -> std::io::Result<(tokio::process::Child, ProcessGroupGuard)> {
    spawn_tokio_command_in_job_suspended_opts(cmd, true).await
}

/// Variant of [`spawn_tokio_command_in_job_suspended`] allowing callers that manage
/// their own Unix `setsid()` `pre_exec` hook (such as [`crate::tools::pty_shell::PtySession`])
/// to skip `cmd.process_group(0)` on Unix while still using `CREATE_SUSPENDED`
/// pre-instruction-0 Job Object attachment on Windows.
pub async fn spawn_tokio_command_in_job_suspended_opts(
    cmd: &mut tokio::process::Command,
    configure_unix_pgroup: bool,
) -> std::io::Result<(tokio::process::Child, ProcessGroupGuard)> {
    #[cfg(unix)]
    if configure_unix_pgroup {
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = configure_unix_pgroup;

    #[cfg(windows)]
    {
        cmd.creation_flags(win_job::CREATE_SUSPENDED);
    }

    let mut child = spawn_tokio_retry_etxtbsy(cmd).await?;

    #[cfg(windows)]
    {
        let Some(pid) = child.id() else {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_millis(250), child.wait()).await;
            return Err(std::io::Error::other(
                "process tree containment failed closed: CREATE_SUSPENDED child missing PID",
            ));
        };
        let Some(raw_handle) = child.raw_handle() else {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_millis(250), child.wait()).await;
            return Err(std::io::Error::other(
                "process tree containment failed closed: CREATE_SUSPENDED child missing raw handle",
            ));
        };
        let job = match win_job::WindowsJob::attach_suspended_raw_handle_fail_closed(raw_handle) {
            Ok(j) => j,
            Err(reason) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_millis(250), child.wait()).await;
                return Err(std::io::Error::other(format!(
                    "process tree containment failed closed: {reason}"
                )));
            }
        };
        let mut guard = ProcessGroupGuard {
            pgid: Some(pid),
            win_job: Some(job),
            containment: JobContainmentState::Verified,
            #[cfg(test)]
            simulated_active_job_processes: false,
            #[cfg(test)]
            simulated_job_accounting_unknown: false,
            #[cfg(test)]
            killed_for_test: false,
            #[cfg(test)]
            disarmed_cleanly_for_test: false,
            armed: true,
        };
        if let Err(err) = win_job::resume_suspended_process_threads(pid) {
            guard.kill();
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_millis(250), child.wait()).await;
            return Err(std::io::Error::other(format!(
                "failed to resume CREATE_SUSPENDED child pid={pid} after job attach: {err}"
            )));
        }
        return Ok((child, guard));
    }

    #[cfg(not(windows))]
    {
        let guard = ProcessGroupGuard::try_from_tokio_child(&mut child)?;
        Ok((child, guard))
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

        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let (mut child, mut guard) = spawn_std_command_in_job_suspended(cmd)?;
        let pgid = child.id();
        let aborted = Arc::new(AtomicBool::new(false));
        let reaped_lock = Arc::new(Mutex::new(false));
        let terminator = guard.terminator(Arc::clone(&reaped_lock));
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
            terminator: ProcessGroupTerminator,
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
                                    terminator.terminate();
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
            terminator.clone(),
        );
        let err_rx = spawn_pipe_reader(
            stderr_pipe,
            "stderr",
            max_output_bytes,
            Arc::clone(&aborted),
            terminator,
        );

        let deadline = std::time::Instant::now() + timeout;
        #[cfg(not(unix))]
        let mut non_unix_status: Option<std::process::ExitStatus> = None;
        loop {
            if aborted.load(Ordering::Acquire) {
                let _ = terminate_pg_and_reap(&mut guard, &mut child, &reaped_lock, true);
                let err = out_rx
                    .recv_timeout(Duration::from_millis(500))
                    .ok()
                    .and_then(Result::err)
                    .or_else(|| {
                        err_rx
                            .recv_timeout(Duration::from_millis(500))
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

        // Once `terminate_pg_and_reap` has delivered `SIGKILL` / `TerminateJobObject`
        // to the entire process group and reaped the leader, only OS scheduler latency on
        // the `spawn_pipe_reader` thread (or a rare `setsid()`-escaped pipe holder) can
        // delay `out_rx` / `err_rx`. Allow 2-5s rather than 200ms so 8 concurrent probes
        // (16 reader threads) under 4-vCPU CI load never falsely time out an exited tool.
        let post_kill_drain_timeout = deadline
            .saturating_duration_since(std::time::Instant::now())
            .clamp(Duration::from_secs(2), Duration::from_secs(5));
        let stdout = match out_first {
            Ok(res) => res?,
            Err(_) => out_rx.recv_timeout(post_kill_drain_timeout).map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "probe subprocess stdout pipe held open past process-group kill",
                )
            })??,
        };
        let stderr = match err_first {
            Ok(res) => res?,
            Err(_) => err_rx.recv_timeout(post_kill_drain_timeout).map_err(|_| {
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

        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());

        let (mut child, mut guard) = spawn_std_command_in_job_suspended(cmd)?;
        let reaped_lock = Arc::new(std::sync::Mutex::new(false));
        let terminator = guard.terminator(Arc::clone(&reaped_lock));
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let aborted = Arc::new(AtomicBool::new(false));

        fn read_sync_capped<R: Read>(
            pipe: Option<R>,
            stream_name: &'static str,
            max_output_bytes: usize,
            aborted: &AtomicBool,
            terminator: &ProcessGroupTerminator,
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
                            terminator.terminate();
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
            let term_out = terminator.clone();
            let term_err = terminator;
            let out_h = s.spawn(move || {
                read_sync_capped(
                    stdout_pipe,
                    "stdout",
                    max_output_bytes,
                    &aborted_out,
                    &term_out,
                )
            });
            let err_h = s.spawn(move || {
                read_sync_capped(
                    stderr_pipe,
                    "stderr",
                    max_output_bytes,
                    &aborted_err,
                    &term_err,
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
            {
                let mut reaped = reaped_lock.lock().unwrap_or_else(|e| e.into_inner());
                guard.kill();
                let _ = child.kill();
                *reaped = true;
            }
            let _ = wait_std_child_bounded(&mut child, Duration::from_secs(2));
            let err = stdout_res
                .err()
                .or_else(|| stderr_res.err())
                .unwrap_or_else(|| std::io::Error::other("grouped subprocess output aborted"));
            return Err(err);
        }

        let status = child.wait()?;
        *reaped_lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        if guard.has_active_job_processes_after_grace(Duration::from_millis(150)) {
            let _ = guard.kill_and_wait_bounded(Duration::from_secs(1));
            return Err(std::io::Error::other(
                "grouped subprocess left lingering descendant processes or unverified job accounting in job object; tree terminated",
            ));
        }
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
    let mut guard = match ProcessGroupGuard::try_from_tokio_child(&mut child) {
        Ok(g) => g,
        Err(err) => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            return Err(err);
        }
    };
    // Keep the leader unreaped until inherited output pipes have reached EOF.
    // Otherwise a descendant can hold a pipe open after the leader was reaped,
    // and an outer timeout can drop the still-armed guard after that numeric
    // pgid has already been reused by an unrelated process group.
    match wait_with_output_without_reaping_capped(&mut child, max_output_bytes).await {
        Ok(output) => {
            if guard.has_active_job_processes_after_grace(Duration::from_millis(150)) {
                let _ = guard.kill_and_wait_bounded(Duration::from_secs(1));
                return Err(std::io::Error::other(
                    "grouped subprocess left lingering descendant processes or unverified job accounting in job object; tree terminated",
                ));
            }
            guard.disarm();
            Ok(output)
        }
        Err(err) => {
            #[cfg(windows)]
            let _ = guard.kill_and_wait_bounded(Duration::from_secs(1));
            #[cfg(not(windows))]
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
pub const DRAIN_GRACE: Duration = Duration::from_millis(500);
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
        let mut sigchld =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::child()).ok();
        loop {
            if process_has_exited_without_reaping(pid)? {
                return Ok(None);
            }
            match sigchld.as_mut() {
                Some(sig) => {
                    let _ = tokio::time::timeout(Duration::from_millis(10), sig.recv()).await;
                }
                None => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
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
#[allow(dead_code)]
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

/// Cross-platform check returning `true` iff `pid` is still a live, non-zombie
/// OS process (`P1.7`).
pub fn is_process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        use nix::errno::Errno;
        use nix::sys::signal::kill;

        let Some(nix_pid) = valid_child_pgid(pid) else {
            return false;
        };
        // If `pid` is a direct child of this process that has already exited into
        // an unreaped zombie, treat it as dead.
        if matches!(process_has_exited_without_reaping(pid), Ok(true)) {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                if let Some(rparen) = stat.rfind(')') {
                    let after = stat[rparen + 1..].trim_start();
                    if after.starts_with('Z') || after.starts_with('X') {
                        return false;
                    }
                }
            }
        }
        match kill(nix_pid, None) {
            Ok(()) | Err(Errno::EPERM) => true,
            Err(Errno::ESRCH) | Err(_) => false,
        }
    }
    #[cfg(windows)]
    {
        win_job::is_pid_alive_windows(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

/// Poll `pids` up to `timeout`, returning `true` as soon as every PID in `pids`
/// has exited (`P1.7` descendant-tree exit verification).
pub fn wait_for_pids_exit_bounded(pids: &[u32], timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if pids.iter().all(|&pid| !is_process_alive(pid)) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return pids.iter().all(|&pid| !is_process_alive(pid));
        }
        std::thread::sleep(Duration::from_millis(10));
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

#[cfg(test)]
#[derive(Clone, Copy, Default)]
pub(crate) struct TestGuardInjection {
    pub(crate) simulate_active_job_processes: bool,
    pub(crate) simulate_job_accounting_unknown: bool,
    pub(crate) force_failed_closed: bool,
}

/// Execute a command with bounded output memory, process-group / Windows Job Object
/// isolation, and timeout enforcement.
///
/// Guarantees:
/// 1. The command runs in its own Unix process group or Windows Job Object
///    (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), failing closed if containment fails.
/// 2. If the returned future is dropped or cancelled, the entire process tree
///    (including grandchildren) is terminated via [`ProcessGroupGuard`].
/// 3. Stdout and stderr are drained concurrently into buffers capped at `max_output_bytes`.
///    Remaining output is drained and discarded to prevent pipe-buffer deadlocks without OOM.
/// 4. If the timeout expires, the whole process tree is terminated and `CommandRunError::Timeout` is returned.
pub async fn run_command_bounded(
    cmd: tokio::process::Command,
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<BoundedCommandOutput, CommandRunError> {
    run_command_bounded_inner(
        cmd,
        timeout,
        max_output_bytes,
        #[cfg(test)]
        None,
    )
    .await
}

pub(crate) async fn run_command_bounded_inner(
    mut cmd: tokio::process::Command,
    timeout: Duration,
    max_output_bytes: usize,
    #[cfg(test)] test_injection: Option<TestGuardInjection>,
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
    #[cfg(test)]
    if let Some(inj) = test_injection {
        if inj.simulate_active_job_processes {
            pg_guard.set_simulated_active_job_processes_for_test(true);
        }
        if inj.simulate_job_accounting_unknown {
            pg_guard.set_simulated_job_accounting_unknown_for_test(true);
        }
        if inj.force_failed_closed {
            pg_guard.set_containment_state_for_test(JobContainmentState::FailedClosed {
                reason: "injected test containment failure".to_string(),
            });
        }
    }
    if let Err(err) = pg_guard.ensure_containment_or_kill() {
        let _ = child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
        return Err(CommandRunError::Spawn(err));
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    struct DrainTasksAbortGuard {
        stdout_task: Option<tokio::task::JoinHandle<DrainStats>>,
        stderr_task: Option<tokio::task::JoinHandle<DrainStats>>,
    }
    impl Drop for DrainTasksAbortGuard {
        fn drop(&mut self) {
            if let Some(ref h) = self.stdout_task {
                h.abort();
            }
            if let Some(ref h) = self.stderr_task {
                h.abort();
            }
        }
    }

    let mut task_guard = DrainTasksAbortGuard {
        stdout_task: Some(tokio::spawn(async move {
            match stdout_pipe {
                Some(s) => drain_capped_with_stats(s, max_output_bytes).await,
                None => (Vec::new(), 0, false),
            }
        })),
        stderr_task: Some(tokio::spawn(async move {
            match stderr_pipe {
                Some(s) => drain_capped_with_stats(s, max_output_bytes).await,
                None => (Vec::new(), 0, false),
            }
        })),
    };

    let wait_res = tokio::time::timeout(timeout, wait_for_exit_without_reaping(&mut child)).await;
    let status_before_drain = match wait_res {
        Ok(Ok(status)) => status,
        Ok(Err(e)) => {
            pg_guard.kill();
            let _ = child.kill().await;
            let _ = child.wait().await;
            drop(task_guard);
            return Err(CommandRunError::Io(e));
        }
        Err(_) => {
            pg_guard.kill();
            let _ = child.kill().await;
            let _ = child.wait().await;
            drop(task_guard);
            return Err(CommandRunError::Timeout(timeout));
        }
    };

    // Await the drains with a short grace period while `pg_guard` remains ARMED
    // (`P1.3`) so a backgrounded descendant holding the pipes open cannot block
    // the caller indefinitely or outlive a mid-drain cancellation.
    //
    // Each drain has its own result slot and a handle is only polled while
    // its slot is empty: a JoinHandle that completed during the grace period
    // must never be polled again (Tokio panics "JoinHandle polled after
    // completion"), and its output must survive into the result.
    let mut stdout_slot: Option<DrainStats> = None;
    let mut stderr_slot: Option<DrainStats> = None;
    {
        let stdout_task = task_guard.stdout_task.as_mut().expect("stdout_task");
        let stderr_task = task_guard.stderr_task.as_mut().expect("stderr_task");
        collect_drains_until(
            tokio::time::Instant::now() + DRAIN_GRACE,
            (stdout_task, &mut stdout_slot),
            (stderr_task, &mut stderr_slot),
        )
        .await;
    }

    let mut killed_descendants = stdout_slot.is_none() || stderr_slot.is_none();
    if killed_descendants {
        // Descendants are still running and holding a pipe open. Kill the
        // process group / Windows Job Object; with it gone, the pipe write ends
        // close and the remaining drain(s) reach EOF. (On Unix the direct child
        // is still unreaped until `child.wait()` below so its pgid cannot be
        // recycled, so send `SIGKILL` immediately without spinning on the
        // zombie leader before `collect_drains_until`.)
        #[cfg(windows)]
        let _ = pg_guard.kill_and_wait_bounded(DRAIN_AFTER_KILL);
        #[cfg(not(windows))]
        pg_guard.kill();
        let stdout_task = task_guard.stdout_task.as_mut().expect("stdout_task");
        let stderr_task = task_guard.stderr_task.as_mut().expect("stderr_task");
        collect_drains_until(
            tokio::time::Instant::now() + DRAIN_AFTER_KILL,
            (stdout_task, &mut stdout_slot),
            (stderr_task, &mut stderr_slot),
        )
        .await;
    }
    if stdout_slot.is_some() {
        let _ = task_guard.stdout_task.take();
    }
    if stderr_slot.is_some() {
        let _ = task_guard.stderr_task.take();
    }
    // Any drain handle that still did not finish is aborted now via `drop(task_guard)`.
    drop(task_guard);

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

    // Even when stdout/stderr reached EOF cleanly, check whether detached
    // descendants remain active inside the Windows Job Object (`P1.3`) BEFORE
    // disarming (since disarming clears `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).
    if !killed_descendants
        && pg_guard.has_active_job_processes_after_grace(Duration::from_millis(150))
    {
        killed_descendants = true;
        let _ = pg_guard.kill_and_wait_bounded(Duration::from_secs(1));
    }

    if !killed_descendants {
        pg_guard.disarm();
    }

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
            assert!(guard.is_containment_verified());
            let _cleanup = ReapPingGuard(Some(child));

            guard.disarm();
            drop(guard);
            assert!(
                win_pid_is_running(pid),
                "disarmed ProcessGroupGuard must clear JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE before closing job handle"
            );
        }

        #[test]
        fn windows_spawn_std_command_in_job_suspended_attaches_before_resume_and_kills_on_drop() {
            let mut cmd = std::process::Command::new("ping.exe");
            cmd.args(["-n", "30", "127.0.0.1"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            let (mut child, guard) = spawn_std_command_in_job_suspended(&mut cmd)
                .expect("spawn CREATE_SUSPENDED in job");
            let pid = child.id();
            assert_eq!(guard.containment_state(), &JobContainmentState::Verified);
            assert!(guard.is_containment_verified());
            assert!(guard.has_active_job_processes());
            drop(guard);
            let _ = wait_std_child_bounded(&mut child, Duration::from_secs(2));
            assert!(
                wait_for_pids_exit_bounded(&[pid], Duration::from_secs(3)),
                "dropping guard from spawn_std_command_in_job_suspended must terminate child pid={pid}"
            );
        }
    }

    mod containment_state_machine_tests {
        use super::containment_machine::{
            attach_child_with_backend, ContainmentBackend, DescendantAttachStatus, RootHandleLookup,
        };
        use super::*;
        use std::collections::HashMap;

        struct MockContainmentBackend {
            root_lookup: RootHandleLookup<u32>,
            create_job_ok: bool,
            assign_root_ok: bool,
            root_alive: bool,
            descendants: Option<Vec<u32>>,
            descendant_outcomes: HashMap<u32, DescendantAttachStatus>,
            terminated_roots: Vec<u32>,
            terminated_pids: Vec<u32>,
            terminated_jobs: Vec<u32>,
        }

        impl Default for MockContainmentBackend {
            fn default() -> Self {
                Self {
                    root_lookup: RootHandleLookup::Opened(100),
                    create_job_ok: true,
                    assign_root_ok: true,
                    root_alive: true,
                    descendants: Some(Vec::new()),
                    descendant_outcomes: HashMap::new(),
                    terminated_roots: Vec::new(),
                    terminated_pids: Vec::new(),
                    terminated_jobs: Vec::new(),
                }
            }
        }

        impl ContainmentBackend for MockContainmentBackend {
            type Job = u32;
            type ProcHandle = u32;

            fn acquire_root_handle(
                &mut self,
                _root_pid: Option<u32>,
            ) -> RootHandleLookup<Self::ProcHandle> {
                self.root_lookup
            }

            fn create_kill_on_close_job(&mut self) -> Option<Self::Job> {
                self.create_job_ok.then_some(777)
            }

            fn assign_root_to_job(&mut self, _job: &Self::Job, _root: &Self::ProcHandle) -> bool {
                self.assign_root_ok
            }

            fn is_root_alive(&mut self, _root: &Self::ProcHandle) -> bool {
                self.root_alive
            }

            fn snapshot_descendants(&mut self, _root_pid: u32) -> Option<Vec<u32>> {
                self.descendants.clone()
            }

            fn attach_descendant(&mut self, _job: &Self::Job, pid: u32) -> DescendantAttachStatus {
                self.descendant_outcomes
                    .get(&pid)
                    .copied()
                    .unwrap_or(DescendantAttachStatus::Assigned)
            }

            fn terminate_root(&mut self, root: &Self::ProcHandle) {
                self.terminated_roots.push(*root);
            }

            fn terminate_pid(&mut self, pid: u32) {
                self.terminated_pids.push(pid);
            }

            fn terminate_job(&mut self, job: &Self::Job) {
                self.terminated_jobs.push(*job);
            }
        }

        #[test]
        fn containment_machine_verifies_direct_handle_and_descendant_sweep() {
            let mut backend = MockContainmentBackend {
                descendants: Some(vec![201, 202, 203]),
                ..Default::default()
            };
            backend
                .descendant_outcomes
                .insert(201, DescendantAttachStatus::AlreadyInJob);
            backend
                .descendant_outcomes
                .insert(202, DescendantAttachStatus::Assigned);
            backend
                .descendant_outcomes
                .insert(203, DescendantAttachStatus::Exited);

            let (job, state) = attach_child_with_backend(&mut backend, Some(100));
            assert_eq!(job, Some(777));
            assert_eq!(state, JobContainmentState::Verified);
            assert!(state.is_verified());
            assert!(backend.terminated_roots.is_empty());
            assert!(backend.terminated_pids.is_empty());
            assert!(backend.terminated_jobs.is_empty());
        }

        #[test]
        fn containment_machine_fails_closed_when_job_creation_or_root_assign_fails_on_live_child() {
            // 1. Job creation fails while child + grandchild are alive -> terminates both.
            let mut no_job = MockContainmentBackend {
                create_job_ok: false,
                descendants: Some(vec![301]),
                ..Default::default()
            };
            let (job, state) = attach_child_with_backend(&mut no_job, Some(100));
            assert!(job.is_none());
            assert!(matches!(state, JobContainmentState::FailedClosed { .. }));
            assert!(!state.is_verified());
            assert_eq!(no_job.terminated_roots, vec![100]);
            assert!(no_job.terminated_pids.contains(&301));

            // 2. Root AssignProcessToJobObject fails while child is alive -> kills root, descendants, job.
            let mut bad_assign = MockContainmentBackend {
                assign_root_ok: false,
                root_alive: true,
                descendants: Some(vec![302]),
                ..Default::default()
            };
            let (job, state) = attach_child_with_backend(&mut bad_assign, Some(100));
            assert!(job.is_none());
            assert!(matches!(state, JobContainmentState::FailedClosed { .. }));
            assert_eq!(bad_assign.terminated_roots, vec![100]);
            assert!(bad_assign.terminated_pids.contains(&302));
            assert_eq!(bad_assign.terminated_jobs, vec![777]);
        }

        #[test]
        fn containment_machine_fails_closed_when_descendant_attach_or_snapshot_fails() {
            // 1. One live descendant fails to attach -> terminates root, all descendants, and job.
            let mut bad_desc = MockContainmentBackend {
                descendants: Some(vec![401, 402]),
                ..Default::default()
            };
            bad_desc
                .descendant_outcomes
                .insert(401, DescendantAttachStatus::Assigned);
            bad_desc
                .descendant_outcomes
                .insert(402, DescendantAttachStatus::FailedWhileAlive);
            let (job, state) = attach_child_with_backend(&mut bad_desc, Some(100));
            assert!(job.is_none());
            assert!(matches!(state, JobContainmentState::FailedClosed { .. }));
            assert_eq!(bad_desc.terminated_roots, vec![100]);
            assert!(bad_desc.terminated_pids.contains(&401));
            assert!(bad_desc.terminated_pids.contains(&402));
            assert_eq!(bad_desc.terminated_jobs, vec![777]);

            // 2. Toolhelp32 snapshot returns None -> fails closed and terminates root + job.
            let mut bad_snap = MockContainmentBackend {
                descendants: None,
                ..Default::default()
            };
            let (job, state) = attach_child_with_backend(&mut bad_snap, Some(100));
            assert!(job.is_none());
            assert!(matches!(state, JobContainmentState::FailedClosed { .. }));
            assert_eq!(bad_snap.terminated_roots, vec![100]);
            assert_eq!(bad_snap.terminated_jobs, vec![777]);
        }

        #[test]
        fn containment_machine_handles_early_root_exit_honestly() {
            // 1. Fast child exited before attach and left zero descendants -> ExitedBeforeAttach.
            let mut fast_clean = MockContainmentBackend {
                assign_root_ok: false,
                root_alive: false,
                descendants: Some(Vec::new()),
                ..Default::default()
            };
            let (job, state) = attach_child_with_backend(&mut fast_clean, Some(100));
            assert!(job.is_none());
            assert_eq!(state, JobContainmentState::ExitedBeforeAttach);
            assert!(state.is_verified());

            // 2. Fast child exited before attach, left a surviving descendant that fails attach -> FailedClosed.
            let mut fast_escaped = MockContainmentBackend {
                root_lookup: RootHandleLookup::AlreadyExited,
                descendants: Some(vec![501]),
                ..Default::default()
            };
            fast_escaped
                .descendant_outcomes
                .insert(501, DescendantAttachStatus::FailedWhileAlive);
            let (job, state) = attach_child_with_backend(&mut fast_escaped, Some(100));
            assert!(job.is_none());
            assert!(matches!(state, JobContainmentState::FailedClosed { .. }));
            assert!(fast_escaped.terminated_pids.contains(&501));
            assert_eq!(fast_escaped.terminated_jobs, vec![777]);

            // 3. PID-open fallback sees AccessDeniedWhileAlive -> FailedClosed.
            let mut denied_live = MockContainmentBackend {
                root_lookup: RootHandleLookup::AccessDeniedWhileAlive,
                descendants: Some(vec![601]),
                ..Default::default()
            };
            let (job, state) = attach_child_with_backend(&mut denied_live, Some(100));
            assert!(job.is_none());
            assert!(matches!(state, JobContainmentState::FailedClosed { .. }));
            assert!(denied_live.terminated_pids.contains(&100));
            assert!(denied_live.terminated_pids.contains(&601));
        }

        #[tokio::test]
        async fn run_command_bounded_fails_closed_on_containment_failure_and_kills_active_job_survivors(
        ) {
            #[cfg(not(windows))]
            let make_echo = || {
                let mut c = tokio::process::Command::new("echo");
                c.arg("containment-probe");
                c
            };
            #[cfg(windows)]
            let make_echo = || {
                let mut c = tokio::process::Command::new("cmd");
                c.args(["/C", "echo containment-probe"]);
                c
            };

            // 1. Injected FailedClosed containment state fails closed at spawn without running unguarded.
            let err = run_command_bounded_inner(
                make_echo(),
                Duration::from_secs(5),
                10_000,
                Some(TestGuardInjection {
                    simulate_active_job_processes: false,
                    simulate_job_accounting_unknown: false,
                    force_failed_closed: true,
                }),
            )
            .await
            .expect_err("FailedClosed containment must abort command execution");
            assert!(
                err.to_string()
                    .contains("process tree containment failed closed"),
                "unexpected error: {err}"
            );

            // 2. Injected active job processes after pipe EOF forces kill and prevents false clean success.
            let out = run_command_bounded_inner(
                make_echo(),
                Duration::from_secs(5),
                10_000,
                Some(TestGuardInjection {
                    simulate_active_job_processes: true,
                    simulate_job_accounting_unknown: false,
                    force_failed_closed: false,
                }),
            )
            .await
            .expect("lingering job process simulation should return killed_descendants output");
            assert!(out.killed_descendants);
            assert!(!out.success());
            assert_eq!(out.exit_code(), Some(-1));
            assert!(String::from_utf8_lossy(&out.stderr)
                .contains("[process_guard] Process group had lingering descendant"));

            // 3. Simulated Windows job-accounting query failure (None / unknown) ALSO fails closed,
            //    triggers kill rather than disarm, and reports failure instead of false clean exit.
            let unknown_out = run_command_bounded_inner(
                make_echo(),
                Duration::from_secs(5),
                10_000,
                Some(TestGuardInjection {
                    simulate_active_job_processes: false,
                    simulate_job_accounting_unknown: true,
                    force_failed_closed: false,
                }),
            )
            .await
            .expect("unknown job accounting simulation should kill tree and report failure");
            assert!(unknown_out.killed_descendants);
            assert!(!unknown_out.success());
            assert_eq!(unknown_out.exit_code(), Some(-1));
            assert!(String::from_utf8_lossy(&unknown_out.stderr)
                .contains("[process_guard] Process group had lingering descendant"));
        }

        #[test]
        fn simulated_job_accounting_unknown_fails_closed_and_kills_instead_of_disarming() {
            assert_eq!(
                JobActiveState::from_raw_count(Some(0)),
                JobActiveState::Empty
            );
            assert_eq!(
                JobActiveState::from_raw_count(Some(3)),
                JobActiveState::Active(3)
            );
            assert_eq!(
                JobActiveState::from_raw_count(None),
                JobActiveState::Unknown
            );
            assert!(JobActiveState::Empty.is_verified_empty());
            assert!(!JobActiveState::Active(1).is_verified_empty());
            assert!(!JobActiveState::Unknown.is_verified_empty());

            let mut clean = ProcessGroupGuard::new(None);
            assert_eq!(clean.job_active_state(), JobActiveState::Empty);
            assert!(!clean.has_active_job_processes());
            assert!(!clean.has_active_job_processes_after_grace(Duration::from_millis(10)));
            clean
                .disarm_if_no_lingering_job_processes(Duration::from_millis(10))
                .expect("clean guard must disarm cleanly");
            assert!(!clean.is_armed());
            assert!(clean.was_disarmed_cleanly_for_test());
            assert!(!clean.was_killed_for_test());

            let mut unknown = ProcessGroupGuard::new(None);
            unknown.set_simulated_job_accounting_unknown_for_test(true);
            assert_eq!(unknown.job_active_state(), JobActiveState::Unknown);
            assert_eq!(
                unknown.job_active_state_after_grace(Duration::from_millis(10)),
                JobActiveState::Unknown
            );
            assert!(
                unknown.has_active_job_processes(),
                "unknown job accounting must fail closed (true) in has_active_job_processes"
            );
            assert!(
                unknown.has_active_job_processes_after_grace(Duration::from_millis(10)),
                "unknown job accounting must fail closed (true) in has_active_job_processes_after_grace"
            );
            let err = unknown
                .disarm_if_no_lingering_job_processes(Duration::from_millis(10))
                .expect_err("unknown job accounting must prevent disarm and return Err");
            assert!(
                err.to_string().contains("unverified job accounting"),
                "unexpected error: {err}"
            );
            assert!(!unknown.is_armed());
            assert!(
                unknown.was_killed_for_test(),
                "unknown job accounting must trigger kill()"
            );
            assert!(
                !unknown.was_disarmed_cleanly_for_test(),
                "unknown job accounting must NOT disarm cleanly"
            );

            let mut active = ProcessGroupGuard::new(None);
            active.set_simulated_active_job_processes_for_test(true);
            let err = active
                .disarm_if_no_lingering_job_processes(Duration::from_millis(10))
                .expect_err("active job descendants must prevent disarm and return Err");
            assert!(err.to_string().contains("lingering descendant processes"));
            assert!(!active.is_armed());
            assert!(active.was_killed_for_test());
            assert!(!active.was_disarmed_cleanly_for_test());
        }

        #[test]
        fn spawn_std_command_in_job_suspended_verifies_containment() {
            #[cfg(not(windows))]
            let mut cmd = {
                let mut c = std::process::Command::new("echo");
                c.arg("suspended-ok");
                c
            };
            #[cfg(windows)]
            let mut cmd = {
                let mut c = std::process::Command::new("cmd");
                c.args(["/C", "echo suspended-ok"]);
                c
            };
            cmd.stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null());
            let (mut child, mut guard) =
                spawn_std_command_in_job_suspended(&mut cmd).expect("spawn in job");
            assert!(guard.is_containment_verified());
            let status = child.wait().expect("wait child");
            assert!(status.success());
            guard.disarm();
            assert!(!guard.is_armed());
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
