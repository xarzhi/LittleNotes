#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! 小纸条 — 使用 GPUI Kit 构建的桌面便签应用。

mod app;
mod autostart;
mod backup;
mod content;
mod db;
mod editor;
mod fonts;
mod hotkeys;
mod image_viewer;
mod images;
mod lock;
mod model;
mod native;
mod note_window;
mod richtext;
mod store;
mod theme;
mod tray;
mod ui;
#[cfg(target_os = "windows")]
mod win32;

use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::*;

use app::open_main_window;
use hotkeys::{HotkeyAction, HotkeyEvent, spawn_listener};
use note_window::open_note_window;
use store::{NotesStore, data_dir};

actions!(xiaozhitiao, [NewNote, FocusSearch, ToggleTheme]);

fn run_hotkey_action(action: HotkeyAction, store: &Entity<NotesStore>, cx: &mut App) {
    match action {
        HotkeyAction::OpenMain => {
            let activated = store.update(cx, |store, cx| store.activate_main_window(cx));
            if !activated && store.read(cx).main_window_handle().is_none() {
                open_main_window(store.clone(), cx);
            }
        }
        HotkeyAction::NewNote => {
            let id = store.update(cx, |store, cx| store.create_note(None, cx));
            open_note_window(store.clone(), id, None, cx);
        }
    }
}

fn notify_hotkey(store: &Entity<NotesStore>, message: String, cx: &mut App) {
    let Some(handle) = store.read(cx).main_window_handle() else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        window.push_notification(
            Notification::warning(message).title("全局快捷键"),
            cx,
        );
    });
}

fn main() {
    let data_path = data_dir();
    // 开机自启传入 --silent：静默启动，只在托盘创建图标，不打开任何窗口。
    let silent_start = autostart::launched_silently();
    // 旧版写入的自启命令没有 --silent，升级后首次运行顺手改写为静默启动。
    autostart::upgrade_startup_command();

    application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // 组件库内置文案（如取色器的调色板 / 色相 / 饱和度 / 亮度）使用中文。
            gpui_kit::component::set_locale("zh-CN");
            // 先注册内置默认字体，后续窗口与组件渲染即可直接使用。
            fonts::register_default_font(cx);

            let store = cx.new(|cx| NotesStore::new(cx, data_path.clone()));
            let dark = store.read(cx).is_dark();
            theme::apply_theme(dark, cx);

            #[cfg(target_os = "macos")]
            let keys = [
                KeyBinding::new("cmd-n", NewNote, None),
                KeyBinding::new("cmd-f", FocusSearch, None),
                KeyBinding::new("cmd-shift-l", ToggleTheme, None),
            ];
            #[cfg(not(target_os = "macos"))]
            let keys = [
                KeyBinding::new("ctrl-n", NewNote, None),
                KeyBinding::new("ctrl-f", FocusSearch, None),
                KeyBinding::new("ctrl-shift-l", ToggleTheme, None),
            ];
            cx.bind_keys(keys);
            // 便签窗口工具栏快捷键（Ctrl/⌘ + B/I/U 等），只在便签窗口内生效。
            cx.bind_keys(note_window::key_bindings());

            // 全局快捷键：默认 Alt+S 打开主窗口，Alt+N 新建便签并打开窗口；
            // 具体组合可在设置页修改，并随设置持久化。
            let (open_main_hotkey, new_note_hotkey) = store.read(cx).hotkeys();
            let (hotkey_tx, mut hotkey_rx) = futures::channel::mpsc::unbounded::<HotkeyEvent>();
            spawn_listener(hotkey_tx, open_main_hotkey, new_note_hotkey);
            let store_for_hotkey = store.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                while let Some(event) = hotkey_rx.next().await {
                    let store = store_for_hotkey.clone();
                    cx.update(|cx| match event {
                        HotkeyEvent::Action(action) => {
                            run_hotkey_action(action, &store, cx);
                        }
                        HotkeyEvent::Fallback {
                            primary,
                            fallback,
                            action: _,
                        } => {
                            notify_hotkey(
                                &store,
                                format!("{primary} 已被其他程序占用，已改用 {fallback}。"),
                                cx,
                            );
                        }
                        HotkeyEvent::Failed { primary } => {
                            notify_hotkey(
                                &store,
                                format!("{primary} 及其备用组合都被占用，无法注册。"),
                                cx,
                            );
                        }
                    });
                }
            })
            .detach();

            // 系统托盘图标：左键单击 / 双击打开主页面，右键菜单提供
            // 「打开主页面」「新建便签」「退出程序」。
            let (tray_tx, mut tray_rx) = futures::channel::mpsc::unbounded::<tray::TrayEvent>();
            tray::spawn_tray(tray_tx);
            let store_for_tray = store.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                while let Some(event) = tray_rx.next().await {
                    let store = store_for_tray.clone();
                    cx.update(|cx| match event {
                        tray::TrayEvent::OpenMain => {
                            run_hotkey_action(HotkeyAction::OpenMain, &store, cx);
                        }
                        tray::TrayEvent::NewNote => {
                            run_hotkey_action(HotkeyAction::NewNote, &store, cx);
                        }
                        tray::TrayEvent::Quit => {
                            tray::shutdown();
                            cx.quit();
                        }
                    });
                }
            })
            .detach();

            // 待办提醒：每 10 秒检查一次到期提醒，弹系统托盘气泡；
            // 主窗口开着时同时弹一条应用内通知。
            let store_for_reminder = store.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(10)).await;
                    let due = cx.update(|cx| {
                        store_for_reminder.update(cx, |store, cx| {
                            store.take_due_reminders(chrono::Local::now(), cx)
                        })
                    });
                    if due.is_empty() {
                        continue;
                    }
                    for item in &due {
                        let body = format!("{} · {}", item.note_title, item.text);
                        tray::notify("待办提醒 · 小纸条", &body);
                    }
                    let _ = cx.update(|cx| {
                        let Some(handle) = store_for_reminder.read(cx).main_window_handle() else {
                            return;
                        };
                        for item in &due {
                            let message = format!("{} · {}", item.note_title, item.text);
                            let _ = handle.update(cx, |_, window, cx| {
                                window.push_notification(
                                    Notification::info(message).title("待办提醒"),
                                    cx,
                                );
                            });
                        }
                    });
                }
            })
            .detach();

            // 系统深浅色轮询：主题设为「跟随系统」时每 2 秒检查一次，系统切换后界面即时跟随。
            let store_for_theme = store.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let _ = cx.update(|cx| {
                        let is_system =
                            store_for_theme.read(cx).theme_pref() == crate::model::ThemePref::System;
                        if is_system {
                            let dark = crate::native::system_prefers_dark();
                            store_for_theme.update(cx, |store, cx| store.set_system_dark(dark, cx));
                        }
                    });
                }
            })
            .detach();

            // 回收站里超过保留期的便签在启动时自动清理。
            store.update(cx, |store, cx| {
                store.purge_expired_trash(cx);
            });

            // 窗口与启动行为：按设置恢复上次还开着的便签窗口；
            // 开机自启的静默启动不打开任何窗口（包括主窗口与便签窗口），只在托盘显示图标。
            if !silent_start {
                let (restore, open_ids) = {
                    let store = store.read(cx);
                    (
                        store.settings().restore_note_windows,
                        store.open_note_ids().to_vec(),
                    )
                };
                open_main_window(store.clone(), cx);
                if restore {
                    for id in open_ids {
                        let exists = store.read(cx).note(&id).is_some_and(|note| !note.trashed);
                        if exists {
                            open_note_window(store.clone(), id, None, cx);
                        }
                    }
                }
            }
        });

    // 退出应用后清理托盘图标（如果还没被托盘菜单的退出流程删除）。
    tray::shutdown();
}
