//! 平台相关的窗口与系统操作。

use gpui_kit::Window;

/// 系统当前是否处于深色模式（Windows 读取注册表 `AppsUseLightTheme`；其他平台默认浅色）。
pub fn system_prefers_dark() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegGetValueW(
                hkey: *mut c_void,
                subkey: *const u16,
                value: *const u16,
                flags: u32,
                data_type: *mut u32,
                data: *mut c_void,
                data_size: *mut u32,
            ) -> i32;
        }

        const HKEY_CURRENT_USER: usize = 0x8000_0001;
        const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

        let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let value: Vec<u16> = "AppsUseLightTheme"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut light: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER as *mut c_void,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut light as *mut u32 as *mut c_void,
                &mut size,
            )
        };
        status == 0 && light == 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// 切换窗口是否始终显示在其他窗口之上（置顶）。
///
/// Windows 上通过 `SetWindowPos(HWND_TOPMOST / HWND_NOTOPMOST)` 实现；
/// 其他平台暂不处理，仅保留调用点。
pub fn set_always_on_top(window: &Window, on_top: bool) {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetWindowPos(
                hwnd: *mut c_void,
                hwnd_insert_after: *mut c_void,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                flags: u32,
            ) -> i32;
        }

        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOMOVE: u32 = 0x0002;
        const SWP_NOACTIVATE: u32 = 0x0010;
        const HWND_TOPMOST: isize = -1;
        const HWND_NOTOPMOST: isize = -2;

        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            let hwnd = win32.hwnd.get() as *mut c_void;
            let insert_after = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST } as *mut c_void;
            unsafe {
                SetWindowPos(
                    hwnd,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, on_top);
    }
}
