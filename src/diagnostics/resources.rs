//! Only inspect the current process. Do not request object names, memory,
//! thread contexts, stacks or another process's handle table.
use serde::{Deserialize, Serialize};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::ERROR_NO_MORE_ITEMS,
    System::{Diagnostics::ProcessSnapshotting::*, Threading::*},
};

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Kinds {
    pub events: u32,
    pub sections: u32,
    pub semaphores: u32,
    pub mutexes: u32,
    pub processes: u32,
    pub threads: u32,
    pub other: u32,
}
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Resources {
    pub threads: Option<u32>,
    pub user: u32,
    pub gdi: u32,
    pub kinds: Option<Kinds>,
}
struct Snapshot(HPSS);
impl Drop for Snapshot {
    fn drop(&mut self) {
        unsafe {
            PssFreeSnapshot(GetCurrentProcess(), self.0);
        }
    }
}
struct Marker(HPSSWALK);
impl Drop for Marker {
    fn drop(&mut self) {
        unsafe {
            PssWalkMarkerFree(self.0);
        }
    }
}
impl Snapshot {
    fn kinds(&self) -> Option<Kinds> {
        let mut cursor = null_mut();
        // SAFETY: The walk marker stays inside the snapshot lifetime. Handle
        // entries are borrowed; neither close nor retain the handles in them.
        unsafe {
            if PssWalkMarkerCreate(null(), &mut cursor) != 0 {
                return None;
            }
            let cursor = Marker(cursor);
            let mut kinds = Kinds::default();
            loop {
                let mut item = PSS_HANDLE_ENTRY::default();
                match PssWalkSnapshot(
                    self.0,
                    PSS_WALK_HANDLES,
                    cursor.0,
                    (&raw mut item).cast(),
                    size_of::<PSS_HANDLE_ENTRY>() as u32,
                ) {
                    ERROR_NO_MORE_ITEMS => return Some(kinds),
                    0 => (),
                    _ => return None,
                }
                match item.ObjectType {
                    PSS_OBJECT_TYPE_PROCESS => kinds.processes += 1,
                    PSS_OBJECT_TYPE_THREAD => kinds.threads += 1,
                    PSS_OBJECT_TYPE_MUTANT => kinds.mutexes += 1,
                    PSS_OBJECT_TYPE_EVENT => kinds.events += 1,
                    PSS_OBJECT_TYPE_SECTION => kinds.sections += 1,
                    PSS_OBJECT_TYPE_SEMAPHORE => kinds.semaphores += 1,
                    _ => kinds.other += 1,
                }
            }
        }
    }
}
pub fn inspect() -> Resources {
    // SAFETY: Only the current process pseudo-handle is used. A snapshot
    // or marker is owned only after a successful call and released on drop.
    unsafe {
        let process = GetCurrentProcess();
        let mut data = Resources {
            user: GetGuiResources(process, GR_USEROBJECTS),
            gdi: GetGuiResources(process, GR_GDIOBJECTS),
            ..Default::default()
        };
        let mut snap = null_mut();
        let flags = PSS_CAPTURE_THREADS
            | PSS_CAPTURE_HANDLES
            | PSS_CAPTURE_HANDLE_TYPE_SPECIFIC_INFORMATION;
        if PssCaptureSnapshot(process, flags, 0, &mut snap) != 0 {
            return data;
        }
        let snap = Snapshot(snap);
        let mut threads = PSS_THREAD_INFORMATION::default();
        if PssQuerySnapshot(
            snap.0,
            PSS_QUERY_THREAD_INFORMATION,
            (&raw mut threads).cast(),
            size_of::<PSS_THREAD_INFORMATION>() as u32,
        ) == 0
        {
            data.threads = Some(threads.ThreadsCaptured);
        }
        data.kinds = snap.kinds();
        data
    }
}
