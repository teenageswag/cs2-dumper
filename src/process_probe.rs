//! Lightweight, non-intrusive process probe for live TUI status indicators.
//!
//! Uses `CreateToolhelp32Snapshot` on Windows so the TUI can display whether
//! `cs2.exe` is running (and its PID) every second without touching memflow
//! or opening a process handle.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessStatus {
    pub running: bool,
    pub pid: Option<u32>,
}

impl ProcessStatus {
    pub const OFFLINE: Self = Self {
        running: false,
        pid: None,
    };
}

#[cfg(windows)]
pub fn probe_process(process_name: &str) -> ProcessStatus {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    type Handle = *mut core::ffi::c_void;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const MAX_PATH: usize = 260;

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
        sz_exe_file: [u16; MAX_PATH],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
        fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap == INVALID_HANDLE_VALUE {
        return ProcessStatus::OFFLINE;
    }

    let mut entry: ProcessEntry32W = unsafe { core::mem::zeroed() };
    entry.dw_size = core::mem::size_of::<ProcessEntry32W>() as u32;

    let mut result = ProcessStatus::OFFLINE;
    unsafe {
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(MAX_PATH);
                let name = OsString::from_wide(&entry.sz_exe_file[..len]);
                if name.to_string_lossy().eq_ignore_ascii_case(process_name) {
                    result = ProcessStatus {
                        running: true,
                        pid: Some(entry.th32_process_id),
                    };
                    break;
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }

    result
}

#[cfg(not(windows))]
pub fn probe_process(_process_name: &str) -> ProcessStatus {
    ProcessStatus::OFFLINE
}
