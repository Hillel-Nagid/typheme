//! Windows taskbar recent files and single-instance handoff.
//!
//! A second launch forwards its document path to the running process and exits.

use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::Mutex;

#[cfg(windows)]
static INCOMING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[cfg(windows)]
pub fn take_incoming() -> Vec<PathBuf> {
    INCOMING
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

pub fn note_recent(path: &Path) {
    #[cfg(windows)]
    windows::add_recent(path);
    #[cfg(not(windows))]
    let _ = path;
}

/// Returns false when this process should exit because another Typheme owns the session.
pub fn claim_or_forward(path: Option<PathBuf>) -> bool {
    #[cfg(windows)]
    {
        windows::claim_or_forward(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        true
    }
}

pub fn start_listener() {
    #[cfg(windows)]
    windows::start_listener();
}

#[cfg(windows)]
mod windows {
    use super::INCOMING;
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const PIPE_ACCESS_INBOUND: u32 = 0x0000_0001;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const SHARD_PATHW: u32 = 3;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(attrs: *mut c_void, initial: i32, name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
        fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer: u32,
            in_buffer: u32,
            timeout: u32,
            attrs: *mut c_void,
        ) -> *mut c_void;
        fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
        fn DisconnectNamedPipe(pipe: *mut c_void) -> i32;
        fn ReadFile(
            handle: *mut c_void,
            buffer: *mut u8,
            bytes: u32,
            read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn WriteFile(
            handle: *mut c_void,
            buffer: *const u8,
            bytes: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            attrs: *mut c_void,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn Sleep(ms: u32);
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHAddToRecentDocs(flags: u32, item: *const c_void);
        fn SetCurrentProcessExplicitAppUserModelID(id: *const u16) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            callback: extern "system" fn(*mut c_void, isize) -> i32,
            param: isize,
        ) -> i32;
        fn GetWindowTextW(window: *mut c_void, text: *mut u16, max: i32) -> i32;
        fn IsWindowVisible(window: *mut c_void) -> i32;
        fn SetForegroundWindow(window: *mut c_void) -> i32;
        fn ShowWindow(window: *mut c_void, cmd: i32) -> i32;
    }

    const PIPE: &str = r"\\.\pipe\Typheme.Open";

    pub fn claim_or_forward(path: Option<PathBuf>) -> bool {
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(wide("Typheme.Editor").as_ptr());
            let mutex = CreateMutexW(
                std::ptr::null_mut(),
                1,
                wide("Typheme.SingleInstance").as_ptr(),
            );
            if mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
                if let Some(path) = path {
                    forward(&path);
                }
                raise_existing();
                return false;
            }
        }
        true
    }

    pub fn start_listener() {
        std::thread::spawn(|| unsafe {
            let name = wide(PIPE);
            loop {
                let pipe = CreateNamedPipeW(
                    name.as_ptr(),
                    PIPE_ACCESS_INBOUND,
                    0,
                    1,
                    4096,
                    4096,
                    0,
                    std::ptr::null_mut(),
                );
                if pipe.is_null() || pipe == usize::MAX as *mut c_void {
                    break;
                }
                if ConnectNamedPipe(pipe, std::ptr::null_mut()) != 0 || GetLastError() == 535 {
                    let mut buffer = [0u8; 4096];
                    let mut read = 0u32;
                    if ReadFile(
                        pipe,
                        buffer.as_mut_ptr(),
                        buffer.len() as u32,
                        &mut read,
                        std::ptr::null_mut(),
                    ) != 0
                        && let Ok(text) = String::from_utf8(buffer[..read as usize].to_vec())
                        && let Ok(mut queue) = INCOMING.lock()
                    {
                        queue.push(PathBuf::from(text.trim()));
                    }
                }
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
            }
        });
    }

    pub fn add_recent(path: &Path) {
        let wide_path = wide(&path.display().to_string());
        unsafe {
            SHAddToRecentDocs(SHARD_PATHW, wide_path.as_ptr().cast());
        }
    }

    fn forward(path: &Path) {
        let bytes = path.display().to_string().into_bytes();
        let name = wide(PIPE);
        unsafe {
            for _ in 0..20 {
                let handle = CreateFileW(
                    name.as_ptr(),
                    GENERIC_WRITE,
                    0,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                );
                if !handle.is_null() && handle != usize::MAX as *mut c_void {
                    let mut written = 0u32;
                    let _ = WriteFile(
                        handle,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    );
                    let _ = CloseHandle(handle);
                    return;
                }
                Sleep(50);
            }
        }
    }

    fn raise_existing() {
        unsafe {
            let _ = EnumWindows(find_typheme, 0);
        }
    }

    extern "system" fn find_typheme(window: *mut c_void, _param: isize) -> i32 {
        unsafe {
            if IsWindowVisible(window) == 0 {
                return 1;
            }
            let mut text = [0u16; 256];
            let len = GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&text[..len as usize]);
                if title.starts_with("Typheme") {
                    let _ = ShowWindow(window, 9);
                    let _ = SetForegroundWindow(window);
                    return 0;
                }
            }
        }
        1
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}
