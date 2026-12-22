//! Kill dependent processes on host exit, including installer helpers.
use anyhow::{Result, ensure};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr::null,
};
use windows_sys::Win32::System::JobObjects::*;
pub fn attach(child: &mut Child) -> Result<OwnedHandle> {
    // SAFETY: the job handle is owned and all pointers live through the call.
    let job = unsafe {
        let raw = CreateJobObjectW(null(), null());
        ensure!(!raw.is_null());
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        ensure!(
            SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32
            ) != 0
        );
        job
    };

    let assigned = unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) };
    ensure!(
        assigned != 0 || child.try_wait()?.is_some(),
        "无法管理子进程"
    );
    Ok(job)
}
