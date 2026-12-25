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

/// 切换窗口最大化 / 还原。
///
/// GPUI 在 Windows 上的 `zoom_window()` 只会最大化（`SW_MAXIMIZE`），
/// 所以已最大化时改由 Win32 `ShowWindow(SW_RESTORE)` 还原到原来的位置和尺寸；
/// 其他平台沿用 GPUI 自带的切换行为。
pub fn toggle_maximize(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        #[link(name = "user32")]
        unsafe extern "system" {
            // 与 GPUI 最大化一致使用异步版本，让窗口消息（WM_SIZE）照常排队处理，
            // 否则在点击回调里同步还原会跳过布局刷新，内容仍按最大化尺寸排版。
            fn ShowWindowAsync(hwnd: *mut c_void, cmd: i32) -> i32;
        }

        const SW_RESTORE: i32 = 9;

        if window.is_maximized() {
            if let Ok(handle) = HasWindowHandle::window_handle(window) {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    let hwnd = win32.hwnd.get() as *mut c_void;
                    unsafe {
                        ShowWindowAsync(hwnd, SW_RESTORE);
                    }
                }
            }
        } else {
            window.zoom_window();
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        window.zoom_window();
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

/// 把窗口隐藏起来（不出现在任务栏和 Alt+Tab 里），用于「关闭主窗口时最小化至托盘」。
pub fn hide_window(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        #[link(name = "user32")]
        unsafe extern "system" {
            fn ShowWindowAsync(hwnd: *mut c_void, cmd: i32) -> i32;
        }

        const SW_HIDE: i32 = 0;

        if let Ok(handle) = HasWindowHandle::window_handle(window) {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                let hwnd = win32.hwnd.get() as *mut c_void;
                unsafe {
                    ShowWindowAsync(hwnd, SW_HIDE);
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}

/// 把隐藏或最小化的窗口重新显示出来（从托盘或全局快捷键唤回主窗口时调用）。
///
/// GPUI 的 `activate_window` 只会还原最小化的窗口，不会把 Win32 隐藏的窗口重新显示，
/// 所以这里先 `ShowWindow` 再交给 GPUI 激活。
pub fn reveal_window(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        #[link(name = "user32")]
        unsafe extern "system" {
            fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
            fn ShowWindowAsync(hwnd: *mut c_void, cmd: i32) -> i32;
            fn IsWindowVisible(hwnd: *mut c_void) -> i32;
            fn IsIconic(hwnd: *mut c_void) -> i32;
        }

        const SW_SHOW: i32 = 5;
        const SW_RESTORE: i32 = 9;

        if let Ok(handle) = HasWindowHandle::window_handle(window) {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                let hwnd = win32.hwnd.get() as *mut c_void;
                unsafe {
                    if IsWindowVisible(hwnd) == 0 {
                        ShowWindow(hwnd, SW_SHOW);
                    }
                    if IsIconic(hwnd) != 0 {
                        ShowWindowAsync(hwnd, SW_RESTORE);
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
    }
}
