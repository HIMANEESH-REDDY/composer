//! Windows job ownership for trusted subprocess cleanup.
//! Assignment follows std::process::Command::spawn, so this is not a sandbox.
use std::{
    ffi::c_void,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr,
    time::{Duration, Instant},
};

type Handle = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    per_process_user_time: i64,
    per_job_user_time: i64,
    flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io_counters: [u64; 6],
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

#[repr(C)]
#[derive(Default)]
struct Accounting {
    times: [i64; 4],
    page_faults: u32,
    total_processes: u32,
    active_processes: u32,
    terminated_processes: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: i32, data: *const c_void, length: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn TerminateJobObject(job: Handle, exit_code: u32) -> i32;
    fn QueryInformationJobObject(
        job: Handle,
        class: i32,
        data: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    #[cfg(test)]
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    #[cfg(test)]
    fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
}

pub(super) struct Job(OwnedHandle);

impl Job {
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: null attributes create an unnamed, non-inheritable handle.
        let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the returned non-null handle is uniquely owned.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        let limits = ExtendedLimits {
            basic: BasicLimits {
                flags: 0x2000,
                ..BasicLimits::default()
            }, // KILL_ON_JOB_CLOSE
            ..ExtendedLimits::default()
        };
        // SAFETY: repr(C) layout and size match JOBOBJECT_EXTENDED_LIMIT_INFORMATION.
        let ok = unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                9,
                ptr::from_ref(&limits).cast(),
                size_of::<ExtendedLimits>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(super) fn attach(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles remain valid for the duration of this call.
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn active(&self) -> io::Result<u32> {
        let mut info = Accounting::default();
        // SAFETY: writable repr(C) accounting record and exact byte size.
        if unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                1,
                ptr::from_mut(&mut info).cast(),
                size_of::<Accounting>() as u32,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(info.active_processes)
    }

    pub(super) fn terminate_and_wait(&self, budget: Duration) -> io::Result<()> {
        if self.active()? == 0 {
            return Ok(());
        }
        // SAFETY: this unnamed job belongs exclusively to this supervisor.
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let start = Instant::now();
        loop {
            if self.active()? == 0 {
                return Ok(());
            }
            if start.elapsed() >= budget {
                return Err(io::Error::other(
                    "Git Windows job cleanup deadline exceeded",
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
pub(super) fn test_process_exited(pid: u32) -> io::Result<bool> {
    // SAFETY: opens only the recorded first-party child with synchronization access.
    let raw = unsafe { OpenProcess(0x0010_0000, 0, pid) };
    if raw.is_null() {
        let err = io::Error::last_os_error();
        // ERROR_INVALID_PARAMETER: the process ID no longer exists.
        return if err.raw_os_error() == Some(87) {
            Ok(true)
        } else {
            Err(err)
        };
    }
    // SAFETY: successful OpenProcess returns an owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: valid synchronization handle; wait briefly for asynchronous OS termination.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 2000) } {
        0 => Ok(true),
        258 => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}
