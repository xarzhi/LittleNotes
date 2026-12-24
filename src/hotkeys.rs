//! 全局快捷键。
//!
//! Windows 上使用 `RegisterHotKey` 注册系统级热键，并在独立线程里运行消息循环；
//! 触发的动作通过 channel 送回 GPUI 主线程执行。快捷键组合保存在设置里，
//! 在设置页修改后通过 [`rebind`] 通知热键线程重新注册（失败时自动回滚）。
//!
//! 默认组合是 Alt+S（打开主窗口）与 Alt+N（新建便签）。如果首次启动时某个默认
//! 组合已被其他程序占用，会自动退回 Alt+Shift+字母，并通知界面更新提示。

use std::fmt;
use std::sync::{OnceLock, RwLock};

use futures::channel::mpsc::UnboundedSender;

#[cfg(target_os = "windows")]
const MOD_ALT: u32 = 0x0001;
#[cfg(target_os = "windows")]
const MOD_CONTROL: u32 = 0x0002;
#[cfg(target_os = "windows")]
const MOD_SHIFT: u32 = 0x0004;
#[cfg(target_os = "windows")]
const MOD_WIN: u32 = 0x0008;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    /// 打开（或激活）主窗口。
    OpenMain,
    /// 新建便签并打开它的独立窗口。
    NewNote,
}

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            HotkeyAction::OpenMain => "打开主窗口",
            HotkeyAction::NewNote => "新建便签",
        }
    }

    pub fn default_hotkey(self) -> Hotkey {
        match self {
            HotkeyAction::OpenMain => Hotkey {
                ctrl: false,
                alt: true,
                shift: false,
                win: false,
                key: HotkeyKey::Letter('S'),
            },
            HotkeyAction::NewNote => Hotkey {
                ctrl: false,
                alt: true,
                shift: false,
                win: false,
                key: HotkeyKey::Letter('N'),
            },
        }
    }
}

/// 快捷键里的主键：字母、数字或功能键 F1–F12。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotkeyKey {
    Letter(char),
    Digit(char),
    Function(u8),
}

impl HotkeyKey {
    /// 解析 `A`–`Z`、`0`–`9`、`F1`–`F12`（大小写不敏感）。
    pub fn parse(token: &str) -> Option<Self> {
        let upper = token.trim().to_ascii_uppercase();
        let mut chars = upper.chars();
        let first = chars.next()?;
        let rest = chars.as_str();
        if rest.is_empty() {
            if first.is_ascii_uppercase() {
                return Some(HotkeyKey::Letter(first));
            }
            if first.is_ascii_digit() {
                return Some(HotkeyKey::Digit(first));
            }
            return None;
        }
        if first == 'F' && (1..=2).contains(&rest.len()) {
            if let Ok(number) = rest.parse::<u8>() {
                if (1..=12).contains(&number) {
                    return Some(HotkeyKey::Function(number));
                }
            }
        }
        None
    }

    pub fn label(self) -> String {
        match self {
            HotkeyKey::Letter(letter) => letter.to_string(),
            HotkeyKey::Digit(digit) => digit.to_string(),
            HotkeyKey::Function(number) => format!("F{number}"),
        }
    }

    #[cfg(target_os = "windows")]
    fn virtual_key(self) -> u32 {
        match self {
            HotkeyKey::Letter(letter) => letter as u32,
            HotkeyKey::Digit(digit) => digit as u32,
            HotkeyKey::Function(number) => 0x70 + u32::from(number) - 1,
        }
    }
}

/// 一组全局快捷键：修饰键（Ctrl / Alt / Shift / Win）加一个主键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: HotkeyKey,
}

impl Hotkey {
    /// 解析形如 `Alt+S`、`Ctrl+Alt+F5` 的规范文本；修饰键顺序不限。
    pub fn parse(raw: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut win = false;
        let mut key = None;
        for token in raw.split('+').map(str::trim).filter(|token| !token.is_empty()) {
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "win" | "super" | "cmd" | "meta" | "platform" => win = true,
                _ => {
                    if key.is_some() {
                        return None;
                    }
                    key = Some(HotkeyKey::parse(token)?);
                }
            }
        }
        let hotkey = Hotkey {
            ctrl,
            alt,
            shift,
            win,
            key: key?,
        };
        hotkey.is_valid().then_some(hotkey)
    }

    /// 全局快捷键必须包含 Ctrl、Alt 或 Win，避免拦截正常的文字输入。
    pub fn is_valid(&self) -> bool {
        self.ctrl || self.alt || self.win
    }

    /// 展示用的按键片段：修饰键在前、主键在后，如 `["Ctrl", "Alt", "N"]`。
    pub fn key_parts(&self) -> Vec<String> {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(self.key.label());
        parts
    }

    #[cfg(target_os = "windows")]
    fn win_modifiers(&self) -> u32 {
        let mut modifiers = 0;
        if self.alt {
            modifiers |= MOD_ALT;
        }
        if self.ctrl {
            modifiers |= MOD_CONTROL;
        }
        if self.shift {
            modifiers |= MOD_SHIFT;
        }
        if self.win {
            modifiers |= MOD_WIN;
        }
        modifiers
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key_parts().join("+"))
    }
}

/// 监听线程发回主线程的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyEvent {
    /// 热键被按下。
    Action(HotkeyAction),
    /// 首选组合被占用，已改用备用组合。
    Fallback {
        primary: String,
        fallback: String,
        action: HotkeyAction,
    },
    /// 组合注册失败。
    Failed { primary: String },
}

const DEFAULT_HINT: &str = "Alt+N 新建便签  ·  Alt+S 打开主窗口";

fn hint_cell() -> &'static RwLock<String> {
    static HINT: OnceLock<RwLock<String>> = OnceLock::new();
    HINT.get_or_init(|| RwLock::new(DEFAULT_HINT.to_string()))
}

/// 当前实际生效的快捷键提示文案，用于界面展示。
#[allow(dead_code)]
pub fn shortcut_hint() -> String {
    hint_cell()
        .read()
        .map(|hint| hint.clone())
        .unwrap_or_else(|_| DEFAULT_HINT.to_string())
}

fn set_hint(text: &str) {
    if let Ok(mut guard) = hint_cell().write() {
        *guard = text.to_string();
    }
}

/// 启动全局快捷键监听线程。
pub fn spawn_listener(tx: UnboundedSender<HotkeyEvent>, open_main: Hotkey, new_note: Hotkey) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::thread::Builder::new()
            .name("xiaozhitiao-hotkeys".to_string())
            .spawn(move || imp::run(tx, open_main, new_note));
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (tx, open_main, new_note);
        set_hint("全局快捷键仅支持 Windows");
    }
}

/// 重新注册两项全局快捷键；失败时保留原来的组合并返回原因。
pub fn rebind(open_main: Hotkey, new_note: Hotkey) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        imp::rebind(open_main, new_note)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (open_main, new_note);
        Err("全局快捷键目前仅支持 Windows。".to_string())
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::sync::mpsc::{self, SyncSender};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use futures::channel::mpsc::UnboundedSender;

    use super::{Hotkey, HotkeyAction, HotkeyEvent, set_hint};

    const MOD_NOREPEAT: u32 = 0x4000;
    const WM_HOTKEY: u32 = 0x0312;
    const WM_REBIND: u32 = 0x8000 + 1;

    const HOTKEY_OPEN_MAIN: i32 = 1;
    const HOTKEY_NEW_NOTE: i32 = 2;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fsmodifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn GetMessageW(
            lpmsg: *mut Msg,
            hwnd: *mut c_void,
            wmsgfiltermin: u32,
            wmsgfiltermax: u32,
        ) -> i32;
        fn TranslateMessage(lpmsg: *const Msg) -> i32;
        fn DispatchMessageW(lpmsg: *const Msg) -> isize;
        fn PostThreadMessageW(idthread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    struct RebindRequest {
        open_main: Hotkey,
        new_note: Hotkey,
        reply: SyncSender<Result<(), String>>,
    }

    struct Controller {
        thread_id: u32,
        commands: mpsc::Sender<RebindRequest>,
    }

    fn controller() -> &'static Mutex<Option<Controller>> {
        static CONTROLLER: OnceLock<Mutex<Option<Controller>>> = OnceLock::new();
        CONTROLLER.get_or_init(|| Mutex::new(None))
    }

    fn slot_for(action: HotkeyAction) -> i32 {
        match action {
            HotkeyAction::OpenMain => HOTKEY_OPEN_MAIN,
            HotkeyAction::NewNote => HOTKEY_NEW_NOTE,
        }
    }

    fn try_register(action: HotkeyAction, hotkey: Hotkey) -> bool {
        let modifiers = hotkey.win_modifiers() | MOD_NOREPEAT;
        unsafe {
            RegisterHotKey(
                std::ptr::null_mut(),
                slot_for(action),
                modifiers,
                hotkey.key.virtual_key(),
            ) != 0
        }
    }

    fn unregister_all(active: &[(i32, HotkeyAction, Hotkey)]) {
        for (slot, _, _) in active {
            unsafe {
                UnregisterHotKey(std::ptr::null_mut(), *slot);
            }
        }
    }

    /// 启动时按设置注册；默认组合被占用时退回 Alt+Shift+字母。
    fn register_initial(
        tx: &UnboundedSender<HotkeyEvent>,
        open_main: Hotkey,
        new_note: Hotkey,
    ) -> Vec<(i32, HotkeyAction, Hotkey)> {
        let mut active = Vec::new();
        for (action, requested) in [
            (HotkeyAction::OpenMain, open_main),
            (HotkeyAction::NewNote, new_note),
        ] {
            if try_register(action, requested) {
                active.push((slot_for(action), action, requested));
                continue;
            }
            if requested == action.default_hotkey() {
                let fallback = Hotkey {
                    shift: true,
                    ..requested
                };
                if try_register(action, fallback) {
                    active.push((slot_for(action), action, fallback));
                    let _ = tx.unbounded_send(HotkeyEvent::Fallback {
                        primary: requested.to_string(),
                        fallback: fallback.to_string(),
                        action,
                    });
                    continue;
                }
            }
            let _ = tx.unbounded_send(HotkeyEvent::Failed {
                primary: requested.to_string(),
            });
        }
        active
    }

    fn refresh_hint(active: &[(i32, HotkeyAction, Hotkey)]) {
        let label = |action: HotkeyAction| {
            active
                .iter()
                .find(|(_, current, _)| *current == action)
                .map(|(_, _, hotkey)| hotkey.to_string())
        };
        let mut parts = Vec::new();
        if let Some(label) = label(HotkeyAction::NewNote) {
            parts.push(format!("{label} 新建便签"));
        }
        if let Some(label) = label(HotkeyAction::OpenMain) {
            parts.push(format!("{label} 打开主窗口"));
        }
        if parts.is_empty() {
            set_hint("全局快捷键不可用（可能被其他程序占用）");
        } else {
            set_hint(&parts.join("  ·  "));
        }
    }

    fn handle_rebind(active: &mut Vec<(i32, HotkeyAction, Hotkey)>, request: RebindRequest) {
        unregister_all(active);
        let mut next = Vec::new();
        let mut failure: Option<String> = None;
        for (action, hotkey) in [
            (HotkeyAction::OpenMain, request.open_main),
            (HotkeyAction::NewNote, request.new_note),
        ] {
            if try_register(action, hotkey) {
                next.push((slot_for(action), action, hotkey));
            } else {
                failure = Some(format!(
                    "{hotkey} 无法注册，可能已被其他程序或系统占用，请换一个组合。"
                ));
                break;
            }
        }

        if let Some(message) = failure {
            // 回滚：注销刚注册的部分，恢复修改前的组合。
            unregister_all(&next);
            let mut restored = Vec::new();
            for (_, action, hotkey) in active.iter() {
                if try_register(*action, *hotkey) {
                    restored.push((slot_for(*action), *action, *hotkey));
                }
            }
            *active = restored;
            refresh_hint(active);
            let _ = request.reply.send(Err(message));
        } else {
            *active = next;
            refresh_hint(active);
            let _ = request.reply.send(Ok(()));
        }
    }

    /// 由界面线程调用：请求热键线程换绑并等待结果。
    pub fn rebind(open_main: Hotkey, new_note: Hotkey) -> Result<(), String> {
        let (thread_id, commands) = {
            let guard = controller()
                .lock()
                .map_err(|_| "快捷键服务状态异常。".to_string())?;
            match guard.as_ref() {
                Some(controller) => (controller.thread_id, controller.commands.clone()),
                None => return Err("快捷键服务尚未启动，请重启小纸条后再试。".to_string()),
            }
        };
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        commands
            .send(RebindRequest {
                open_main,
                new_note,
                reply: reply_tx,
            })
            .map_err(|_| "快捷键服务已停止。".to_string())?;
        unsafe {
            PostThreadMessageW(thread_id, WM_REBIND, 0, 0);
        }
        reply_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "快捷键服务没有响应，请重试。".to_string())?
    }

    pub fn run(tx: UnboundedSender<HotkeyEvent>, open_main: Hotkey, new_note: Hotkey) {
        let (cmd_tx, cmd_rx) = mpsc::channel::<RebindRequest>();
        if let Ok(mut guard) = controller().lock() {
            *guard = Some(Controller {
                thread_id: unsafe { GetCurrentThreadId() },
                commands: cmd_tx,
            });
        }

        let mut active = register_initial(&tx, open_main, new_note);
        refresh_hint(&active);

        unsafe {
            let mut msg: Msg = std::mem::zeroed();
            loop {
                let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
                if ret <= 0 {
                    break;
                }
                match msg.message {
                    WM_HOTKEY => {
                        let slot = msg.wparam as i32;
                        if let Some((_, action, _)) =
                            active.iter().find(|(current, _, _)| *current == slot)
                        {
                            if tx.unbounded_send(HotkeyEvent::Action(*action)).is_err() {
                                break;
                            }
                        }
                    }
                    WM_REBIND => {
                        while let Ok(request) = cmd_rx.try_recv() {
                            handle_rebind(&mut active, request);
                        }
                    }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            unregister_all(&active);
        }
        if let Ok(mut guard) = controller().lock() {
            *guard = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hotkey, HotkeyAction, HotkeyKey};

    #[test]
    fn parse_and_display_roundtrip() {
        let hotkey = Hotkey::parse("ctrl+alt+f5").unwrap();
        assert!(hotkey.ctrl && hotkey.alt && !hotkey.shift && !hotkey.win);
        assert_eq!(hotkey.key, HotkeyKey::Function(5));
        assert_eq!(hotkey.to_string(), "Ctrl+Alt+F5");
        assert_eq!(Hotkey::parse(&hotkey.to_string()), Some(hotkey));
    }

    #[test]
    fn digits_and_single_letters_are_supported() {
        let digit = Hotkey::parse("Win+1").unwrap();
        assert_eq!(digit.key, HotkeyKey::Digit('1'));
        assert_eq!(digit.to_string(), "Win+1");
        let letter = Hotkey::parse("Shift+Alt+N").unwrap();
        assert_eq!(letter.key, HotkeyKey::Letter('N'));
        assert_eq!(letter.to_string(), "Alt+Shift+N");
    }

    #[test]
    fn invalid_combinations_are_rejected() {
        // 只有 Shift 会拦截普通输入，不允许。
        assert!(Hotkey::parse("Shift+N").is_none());
        assert!(Hotkey::parse("N").is_none());
        assert!(Hotkey::parse("Alt+F13").is_none());
        assert!(Hotkey::parse("Alt+Ctrl+N+M").is_none());
        assert!(Hotkey::parse("").is_none());
    }

    #[test]
    fn defaults_match_the_documented_keys() {
        assert_eq!(HotkeyAction::OpenMain.default_hotkey().to_string(), "Alt+S");
        assert_eq!(HotkeyAction::NewNote.default_hotkey().to_string(), "Alt+N");
    }
}
