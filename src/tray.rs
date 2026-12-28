//! 系统托盘图标（Windows）。
//!
//! 程序启动时在系统托盘创建一个图标，并弹出右键菜单：
//! 「打开主页面」「新建便签」「退出程序」；左键单击或双击托盘图标也会打开主页面。
//! 菜单点击与图标点击都通过 channel 送回 GPUI 主线程执行。
//!
//! 实现上不依赖额外 crate：在独立线程里创建一个隐藏的 Win32 窗口并运行消息循环，
//! 用 `Shell_NotifyIconW` 显示图标、用 `TrackPopupMenu` 弹出右键菜单；
//! 退出时通过 [`shutdown`] 向隐藏窗口发送 `WM_CLOSE` 删除图标并结束该线程。

use futures::channel::mpsc::UnboundedSender;

/// 托盘图标触发的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// 打开 / 唤回主窗口。
    OpenMain,
    /// 新建一条便签并打开它的窗口。
    NewNote,
    /// 退出整个程序。
    Quit,
}

#[cfg(target_os = "windows")]
mod imp {
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use futures::channel::mpsc::UnboundedSender;

    use super::TrayEvent;
    use crate::win32::{DispatchMessageW, GetMessageW, Msg, Point, TranslateMessage};

    const ICON_ID: u32 = 1;
    /// 自定义回调消息：托盘图标的鼠标事件都会发到隐藏窗口的这个消息上。
    const WM_TRAY: u32 = 0x8000 + 1;
    /// 自定义消息：请求弹出托盘气泡通知（文本从 NOTIFY_QUEUE 里取）。
    const WM_TRAY_NOTIFY: u32 = 0x8000 + 2;

    const WM_NULL: u32 = 0x0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_CONTEXTMENU: u32 = 0x007B;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONUP: u32 = 0x0205;

    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 0x0001;
    const NIF_ICON: u32 = 0x0002;
    const NIF_TIP: u32 = 0x0004;
    const NIF_INFO: u32 = 0x0010;
    const NIIF_INFO: u32 = 0x00000001;

    const IMAGE_ICON: u32 = 1;
    const LR_DEFAULTSIZE: u32 = 0x0040;
    const LR_SHARED: u32 = 0x8000;

    const MF_STRING: u32 = 0x0000;
    const MF_SEPARATOR: u32 = 0x0800;

    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_NONOTIFY: u32 = 0x0080;
    const TPM_RETURNCMD: u32 = 0x0100;

    const CMD_OPEN_MAIN: u32 = 1;
    const CMD_NEW_NOTE: u32 = 2;
    const CMD_QUIT: u32 = 3;

    static SENDER: OnceLock<Mutex<Option<UnboundedSender<TrayEvent>>>> = OnceLock::new();
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    /// 待弹出的气泡通知队列（标题 + 正文），由任意线程写入、托盘线程取出显示。
    static NOTIFY_QUEUE: OnceLock<Mutex<VecDeque<(String, String)>>> = OnceLock::new();

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        h_wnd: *mut c_void,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: *mut c_void,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: *mut c_void,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassExW(class: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: *mut c_void,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> *mut c_void;
        fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DestroyWindow(hwnd: *mut c_void) -> i32;
        fn PostQuitMessage(code: i32);
        fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn LoadImageW(
            instance: *mut c_void,
            name: *const u16,
            kind: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut c_void;
        fn CreatePopupMenu() -> *mut c_void;
        fn AppendMenuW(menu: *mut c_void, flags: u32, id: usize, item: *const u16) -> i32;
        fn SetMenuDefaultItem(menu: *mut c_void, item: u32, by_position: u32) -> i32;
        fn TrackPopupMenu(
            menu: *mut c_void,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: *mut c_void,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(menu: *mut c_void) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *const NotifyIconDataW) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn send(event: TrayEvent) {
        if let Some(slot) = SENDER.get() {
            if let Ok(guard) = slot.lock() {
                if let Some(tx) = guard.as_ref() {
                    let _ = tx.unbounded_send(event);
                }
            }
        }
    }

    unsafe fn add_icon(hwnd: *mut c_void) -> bool {
        unsafe {
            let instance = GetModuleHandleW(null());
            // 资源 ID 为 1 的图标（assets/app.rc），与窗口图标、exe 图标是同一份。
            let icon = LoadImageW(
                instance,
                1 as *const u16,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            );
            let mut data: NotifyIconDataW = std::mem::zeroed();
            data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
            data.h_wnd = hwnd;
            data.u_id = ICON_ID;
            data.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.u_callback_message = WM_TRAY;
            data.h_icon = icon;
            let tip = wide("小纸条 · 桌面便签");
            for (slot, unit) in data.sz_tip.iter_mut().zip(tip.iter()) {
                *slot = *unit;
            }
            if Shell_NotifyIconW(NIM_ADD, &data) != 0 {
                return true;
            }
            // 已存在（例如资源管理器重启后我们重复添加）时改为更新。
            Shell_NotifyIconW(NIM_MODIFY, &data) != 0
        }
    }

    unsafe fn remove_icon(hwnd: *mut c_void) {
        unsafe {
            let mut data: NotifyIconDataW = std::mem::zeroed();
            data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
            data.h_wnd = hwnd;
            data.u_id = ICON_ID;
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    /// 从队列取出下一条通知，用托盘气泡（NIF_INFO）显示出来。
    unsafe fn show_notification(hwnd: *mut c_void) {
        unsafe {
            let next = NOTIFY_QUEUE
                .get()
                .and_then(|slot| slot.lock().ok().and_then(|mut queue| queue.pop_front()));
            let Some((title, body)) = next else {
                return;
            };
            let mut data: NotifyIconDataW = std::mem::zeroed();
            data.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
            data.h_wnd = hwnd;
            data.u_id = ICON_ID;
            data.u_flags = NIF_INFO;
            data.dw_info_flags = NIIF_INFO;
            let title: String = title.chars().take(60).collect();
            let body: String = body.chars().take(250).collect();
            for (slot, unit) in data.sz_info_title[..63]
                .iter_mut()
                .zip(title.encode_utf16().chain(Some(0)))
            {
                *slot = unit;
            }
            for (slot, unit) in data.sz_info[..255]
                .iter_mut()
                .zip(body.encode_utf16().chain(Some(0)))
            {
                *slot = unit;
            }
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    /// 在鼠标位置弹出托盘右键菜单，并把选中的项送回主线程。
    unsafe fn show_menu(hwnd: *mut c_void) {        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let open_main = wide("打开主页面");
            let new_note = wide("新建便签");
            let quit = wide("退出程序");
            AppendMenuW(menu, MF_STRING, CMD_OPEN_MAIN as usize, open_main.as_ptr());
            AppendMenuW(menu, MF_STRING, CMD_NEW_NOTE as usize, new_note.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, quit.as_ptr());
            // 「打开主页面」作为默认项加粗显示。
            SetMenuDefaultItem(menu, CMD_OPEN_MAIN, 0);

            let mut cursor = Point { x: 0, y: 0 };
            GetCursorPos(&mut cursor);
            // 先把自己设为前台窗口，菜单点击别处时才能正常收起。
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                cursor.x,
                cursor.y,
                0,
                hwnd,
                null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);

            match command as u32 {
                CMD_OPEN_MAIN => send(TrayEvent::OpenMain),
                CMD_NEW_NOTE => send(TrayEvent::NewNote),
                CMD_QUIT => send(TrayEvent::Quit),
                _ => {}
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: *mut c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        match msg {
            WM_CLOSE => {
                unsafe {
                    remove_icon(hwnd);
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            WM_TRAY => {
                // 经典通知格式下 lParam 的低 16 位是鼠标消息。
                let mouse = (lparam as usize & 0xFFFF) as u32;
                match mouse {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => send(TrayEvent::OpenMain),
                    WM_RBUTTONUP | WM_CONTEXTMENU => unsafe { show_menu(hwnd) },
                    _ => {}
                }
                0
            }
            WM_TRAY_NOTIFY => {
                unsafe { show_notification(hwnd) };
                0
            }
            other => {
                let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
                if taskbar_created != 0 && other == taskbar_created {
                    // 资源管理器重启后任务栏上原来的图标会消失，收到这条消息时重新添加。
                    unsafe {
                        add_icon(hwnd);
                    }
                    return 0;
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
    }

    unsafe fn run_message_loop() {
        unsafe {
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                Ordering::Relaxed,
            );
            let instance = GetModuleHandleW(null());
            let class_name = wide("XiaozhitiaoTrayIcon");
            let window_name = wide("Xiaozhitiao Tray");
            let class = WndClassExW {
                cb_size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0,
                lpfn_wnd_proc: Some(wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                lpsz_menu_name: null(),
                lpsz_class_name: class_name.as_ptr(),
                h_icon_sm: null_mut(),
            };
            // 类已注册过（例如重复初始化）时忽略失败，直接创建窗口。
            RegisterClassExW(&class);

            // 一个没有 WS_VISIBLE 的普通顶层窗口：不出现在任务栏，只用来接收托盘回调消息。
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return;
            }
            TRAY_HWND.store(hwnd as isize, Ordering::Relaxed);
            add_icon(hwnd);

            let mut msg: Msg = std::mem::zeroed();
            loop {
                let result = GetMessageW(&mut msg, null_mut(), 0, 0);
                if result <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            TRAY_HWND.store(0, Ordering::Relaxed);
        }
    }

    pub(super) fn spawn(tx: UnboundedSender<TrayEvent>) {
        let slot = SENDER.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(tx);
        }
        let _ = std::thread::Builder::new()
            .name("tray-icon".to_string())
            .spawn(|| unsafe { run_message_loop() });
    }

    pub(super) fn shutdown() {
        let hwnd = TRAY_HWND.swap(0, Ordering::Relaxed);
        if hwnd == 0 {
            return;
        }
        unsafe {
            PostMessageW(hwnd as *mut c_void, WM_CLOSE, 0, 0);
        }
        // 等托盘线程把图标删掉再返回（最多约 500ms），避免退出后任务栏残留幽灵图标。
        for _ in 0..100 {
            if TRAY_HWND.load(Ordering::Relaxed) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 弹出一条托盘气泡通知（任何线程都可以调用；托盘线程负责真正显示）。
    pub(super) fn notify(title: &str, body: &str) {
        let queue = NOTIFY_QUEUE.get_or_init(|| Mutex::new(VecDeque::new()));
        if let Ok(mut queue) = queue.lock() {
            // 积压时只保留最近 6 条，避免一次涌出大量过期提醒。
            while queue.len() >= 6 {
                queue.pop_front();
            }
            queue.push_back((title.to_string(), body.to_string()));
        }
        let hwnd = TRAY_HWND.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as *mut c_void, WM_TRAY_NOTIFY, 0, 0);
            }
        }
    }
}

/// 创建托盘图标并在后台线程里处理点击与右键菜单。
pub fn spawn_tray(tx: UnboundedSender<TrayEvent>) {
    #[cfg(target_os = "windows")]
    {
        imp::spawn(tx);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = tx;
    }
}

/// 移除托盘图标并结束后台消息循环（退出程序前调用）。
pub fn shutdown() {
    #[cfg(target_os = "windows")]
    {
        imp::shutdown();
    }
}

/// 弹出系统托盘气泡通知（用于待办提醒）；非 Windows 平台为空操作。
pub fn notify(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        imp::notify(title, body);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (title, body);
    }
}
