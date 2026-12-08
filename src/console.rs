//! Windows console attachment, UAC elevation, and standalone-window ESC wait.

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    type Handle = *mut core::ffi::c_void;
    type Hwnd = *mut core::ffi::c_void;
    type Hinstance = *mut core::ffi::c_void;
    type Hkey = *mut core::ffi::c_void;

    const STD_INPUT_HANDLE: i32 = -10;
    const STD_OUTPUT_HANDLE: i32 = -11;
    const STD_ERROR_HANDLE: i32 = -12;
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    const FILE_TYPE_DISK: u32 = 0x0001;
    const FILE_TYPE_PIPE: u32 = 0x0003;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    const KEY_EVENT: u16 = 0x0001;
    const VK_ESCAPE: u16 = 0x1B;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20;
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SEE_MASK_NO_CONSOLE: u32 = 0x0000_8000;
    const SW_HIDE: i32 = 0;
    const SW_SHOWNORMAL: i32 = 1;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeyEventRecord {
        b_key_down: i32,
        w_repeat_count: u16,
        w_virtual_key_code: u16,
        w_virtual_scan_code: u16,
        u_char: u16,
        dw_control_key_state: u32,
    }

    #[repr(C)]
    union InputEventUnion {
        key_event: KeyEventRecord,
        _pad: [u32; 4],
    }

    #[repr(C)]
    struct InputRecord {
        event_type: u16,
        _pad: u16,
        event: InputEventUnion,
    }

    #[repr(C)]
    struct ShellExecuteInfoW {
        cb_size: u32,
        f_mask: u32,
        hwnd: Hwnd,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: Hinstance,
        lp_id_list: *mut core::ffi::c_void,
        lp_class: *const u16,
        hkey_class: Hkey,
        dw_hot_key: u32,
        h_icon_or_monitor: Handle,
        h_process: Handle,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleProcessList(lpdw_process_list: *mut u32, dw_process_count: u32) -> u32;
        fn FreeConsole() -> i32;
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn AllocConsole() -> i32;
        fn GetStdHandle(n_std_handle: i32) -> Handle;
        fn SetStdHandle(n_std_handle: i32, h_handle: Handle) -> i32;
        fn GetFileType(h_file: Handle) -> u32;
        fn FlushConsoleInputBuffer(h_console_input: Handle) -> i32;
        fn ReadConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *mut InputRecord,
            n_length: u32,
            lp_number_of_events_read: *mut u32,
        ) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn GetCurrentProcessId() -> u32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut u32) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(
            process_handle: Handle,
            desired_access: u32,
            token_handle: *mut Handle,
        ) -> i32;
        fn GetTokenInformation(
            token_handle: Handle,
            token_information_class: u32,
            token_information: *mut core::ffi::c_void,
            token_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
    }

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(core::iter::once(0)).collect()
    }

    fn quote_arg(arg: &str) -> String {
        if arg.is_empty() || arg.contains([' ', '\t', '"']) {
            let escaped = arg.replace('"', "\\\"");
            format!("\"{}\"", escaped)
        } else {
            arg.to_string()
        }
    }

    fn is_redirected_handle(h: Handle) -> bool {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return false;
        }
        let ty = unsafe { GetFileType(h) };
        ty == FILE_TYPE_DISK || ty == FILE_TYPE_PIPE
    }

    /// Attach a `windows_subsystem = "windows"` process to its parent console
    /// for CLI execution while keeping any redirected pipe/file standard handles.
    pub fn attach_parent_console_default() -> bool {
        unsafe {
            let orig_in = GetStdHandle(STD_INPUT_HANDLE);
            let orig_out = GetStdHandle(STD_OUTPUT_HANDLE);
            let orig_err = GetStdHandle(STD_ERROR_HANDLE);

            let keep_in = is_redirected_handle(orig_in);
            let keep_out = is_redirected_handle(orig_out);
            let keep_err = is_redirected_handle(orig_err);

            let attached = AttachConsole(ATTACH_PARENT_PROCESS) != 0;

            if keep_in {
                SetStdHandle(STD_INPUT_HANDLE, orig_in);
            }
            if keep_out {
                SetStdHandle(STD_OUTPUT_HANDLE, orig_out);
            }
            if keep_err {
                SetStdHandle(STD_ERROR_HANDLE, orig_err);
            }

            attached
        }
    }

    pub fn is_standalone_console() -> bool {
        let mut pids = [0u32; 4];
        let count = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) };
        count <= 1
    }

    pub fn is_elevated() -> bool {
        unsafe {
            let mut token: Handle = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elev = TokenElevation {
                token_is_elevated: 0,
            };
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TOKEN_ELEVATION_CLASS,
                (&mut elev as *mut TokenElevation).cast(),
                core::mem::size_of::<TokenElevation>() as u32,
                &mut ret_len,
            );
            CloseHandle(token);
            ok != 0 && elev.token_is_elevated != 0
        }
    }

    pub fn attach_parent_console(parent_pid: u32) -> bool {
        unsafe {
            let orig_in = GetStdHandle(STD_INPUT_HANDLE);
            let orig_out = GetStdHandle(STD_OUTPUT_HANDLE);
            let orig_err = GetStdHandle(STD_ERROR_HANDLE);

            let keep_in = is_redirected_handle(orig_in);
            let keep_out = is_redirected_handle(orig_out);
            let keep_err = is_redirected_handle(orig_err);

            FreeConsole();
            let ok = if AttachConsole(parent_pid) != 0 {
                true
            } else {
                AllocConsole();
                false
            };

            if keep_in {
                SetStdHandle(STD_INPUT_HANDLE, orig_in);
            }
            if keep_out {
                SetStdHandle(STD_OUTPUT_HANDLE, orig_out);
            }
            if keep_err {
                SetStdHandle(STD_ERROR_HANDLE, orig_err);
            }

            ok
        }
    }

    pub fn relaunch_elevated(in_parent_console: bool) -> anyhow::Result<i32> {
        let exe = std::env::current_exe()?;
        let cwd = std::env::current_dir()?;

        let mut args: Vec<String> = std::env::args().skip(1).map(|a| quote_arg(&a)).collect();
        if in_parent_console {
            let pid = unsafe { GetCurrentProcessId() };
            args.push("--attach-console".to_string());
            args.push(pid.to_string());
        } else {
            args.push("--wait-esc".to_string());
        }

        let verb_w = to_wide(OsStr::new("runas"));
        let exe_w = to_wide(exe.as_os_str());
        let params_str = args.join(" ");
        let params_w = to_wide(OsStr::new(&params_str));
        let cwd_w = to_wide(cwd.as_os_str());

        let mut sei = ShellExecuteInfoW {
            cb_size: core::mem::size_of::<ShellExecuteInfoW>() as u32,
            f_mask: if in_parent_console {
                SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE
            } else {
                0
            },
            hwnd: ptr::null_mut(),
            lp_verb: verb_w.as_ptr(),
            lp_file: exe_w.as_ptr(),
            lp_parameters: params_w.as_ptr(),
            lp_directory: cwd_w.as_ptr(),
            n_show: if in_parent_console {
                SW_HIDE
            } else {
                SW_SHOWNORMAL
            },
            h_inst_app: ptr::null_mut(),
            lp_id_list: ptr::null_mut(),
            lp_class: ptr::null(),
            hkey_class: ptr::null_mut(),
            dw_hot_key: 0,
            h_icon_or_monitor: ptr::null_mut(),
            h_process: ptr::null_mut(),
        };

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok == 0 {
            anyhow::bail!("administrator elevation was cancelled or failed");
        }

        if in_parent_console && !sei.h_process.is_null() {
            unsafe {
                WaitForSingleObject(sei.h_process, INFINITE);
                let mut exit_code = 0u32;
                GetExitCodeProcess(sei.h_process, &mut exit_code);
                CloseHandle(sei.h_process);
                return Ok(exit_code as i32);
            }
        }

        Ok(0)
    }

    pub fn wait_for_escape() {
        eprintln!();
        eprintln!("  Press ESC to close...");
        unsafe {
            let h_in = GetStdHandle(STD_INPUT_HANDLE);
            if h_in.is_null() {
                return;
            }
            FlushConsoleInputBuffer(h_in);
            let mut rec = core::mem::zeroed::<InputRecord>();
            let mut read = 0u32;
            while ReadConsoleInputW(h_in, &mut rec, 1, &mut read) != 0 {
                if read > 0
                    && rec.event_type == KEY_EVENT
                    && rec.event.key_event.b_key_down != 0
                    && rec.event.key_event.w_virtual_key_code == VK_ESCAPE
                {
                    break;
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn attach_parent_console_default() -> bool {
        true
    }
    pub fn is_standalone_console() -> bool {
        false
    }
    pub fn is_elevated() -> bool {
        true
    }
    pub fn attach_parent_console(_parent_pid: u32) -> bool {
        true
    }
    pub fn relaunch_elevated(_in_parent_console: bool) -> anyhow::Result<i32> {
        Ok(0)
    }
    pub fn wait_for_escape() {}
}

pub use win::{
    attach_parent_console, attach_parent_console_default, is_elevated, is_standalone_console,
    relaunch_elevated, wait_for_escape,
};
