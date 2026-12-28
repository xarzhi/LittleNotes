//! 独立便签窗口：每张便签都有自己的可调整大小的窗口、随机纸色（顶栏颜色按钮弹出八色下拉可任选）、所见即所得的
//! 富文本编辑区，右上角提供窗口置顶、最小化、最大化 / 还原与关闭按钮。
//!
//! 编辑区是一个自绘的富文本视图：正文是纯文本，格式以样式区间 + 行首块级前缀
//! 保存（见 `richtext`），`editor` 负责排版与绘制；键盘输入、输入法、撤销与
//! 复制粘贴由一个透明的 `Textarea` 承担，它只作为「输入引擎」藏在视图后面。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::component::Selectable;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::prelude::StyledImage as _;
use gpui_kit::InteractiveElement as _;
use gpui_kit::*;

use chrono::Local;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use crate::editor::{self, EditorLayout, ImageResolver, LayoutColors, PaintState, RowKind};
use crate::image_viewer::{GalleryItem, ViewerState};
use crate::images;
use crate::model::{
    NoteColor, Reminder, UNTITLED, WindowGeometry, format_edited_at, format_reminder_at,
};
use crate::native::{set_always_on_top, toggle_maximize};
use crate::richtext::{self, BlockKind, ColorKind, StyleFlag, StyleSpan};
use crate::store::{NotesStore, UNCATEGORIZED};
use crate::theme::{
    MEDIUM, Paper, Palette, SEMIBOLD, category_color, c, palette, paper, ui_font_family,
};
use crate::ui::{dot, icon, logo_mark};

/// 便签窗口的默认尺寸。
pub const NOTE_WINDOW_WIDTH: f32 = 400.;
pub const NOTE_WINDOW_HEIGHT: f32 = 550.;
/// 便签窗口允许的最小尺寸。
pub const NOTE_WINDOW_MIN_WIDTH: f32 = 330.;
pub const NOTE_WINDOW_MIN_HEIGHT: f32 = 400.;
/// 光标闪烁的半个周期（毫秒），与系统常见文本光标节奏一致。
const CARET_BLINK_INTERVAL_MS: u64 = 500;

actions!(
    xiaozhitiao,
    [
        FormatBold,
        FormatItalic,
        FormatUnderline,
        FormatStrike,
        FormatTodo,
        FormatBullet,
        FormatOrdered,
        FormatQuote,
        OpenLinkPanel,
        ToggleTextColor,
        ToggleHighlight,
        InsertImage,
    ]
);

/// 工具栏快捷键绑定：Windows 用 Ctrl，macOS 用 Cmd。
///
/// 全部选用字母键组合，避开 Windows 下 `Ctrl+Shift+数字` 这类因键盘布局
/// 被转换成符号而匹配不上的组合。
pub fn key_bindings() -> Vec<KeyBinding> {
    #[cfg(target_os = "macos")]
    let bindings = vec![
        KeyBinding::new("cmd-b", FormatBold, None),
        KeyBinding::new("cmd-i", FormatItalic, None),
        KeyBinding::new("cmd-u", FormatUnderline, None),
        KeyBinding::new("cmd-shift-x", FormatStrike, None),
        KeyBinding::new("cmd-shift-t", FormatTodo, None),
        KeyBinding::new("cmd-shift-l", FormatBullet, None),
        KeyBinding::new("cmd-shift-o", FormatOrdered, None),
        KeyBinding::new("cmd-shift-q", FormatQuote, None),
        KeyBinding::new("cmd-k", OpenLinkPanel, None),
        KeyBinding::new("cmd-shift-f", ToggleTextColor, None),
        KeyBinding::new("cmd-shift-h", ToggleHighlight, None),
        KeyBinding::new("cmd-shift-i", InsertImage, None),
    ];
    #[cfg(not(target_os = "macos"))]
    let bindings = vec![
        KeyBinding::new("ctrl-b", FormatBold, None),
        KeyBinding::new("ctrl-i", FormatItalic, None),
        KeyBinding::new("ctrl-u", FormatUnderline, None),
        KeyBinding::new("ctrl-shift-x", FormatStrike, None),
        KeyBinding::new("ctrl-shift-t", FormatTodo, None),
        KeyBinding::new("ctrl-shift-l", FormatBullet, None),
        KeyBinding::new("ctrl-shift-o", FormatOrdered, None),
        KeyBinding::new("ctrl-shift-q", FormatQuote, None),
        KeyBinding::new("ctrl-k", OpenLinkPanel, None),
        KeyBinding::new("ctrl-shift-f", ToggleTextColor, None),
        KeyBinding::new("ctrl-shift-h", ToggleHighlight, None),
        KeyBinding::new("ctrl-shift-i", InsertImage, None),
    ];
    bindings
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    None,
    Link,
}

pub struct NoteWindowView {
    store: Entity<NotesStore>,
    note_id: String,
    title_input: Entity<InputState>,
    /// 隐藏的输入引擎：负责键盘输入、输入法、撤销与剪贴板；显示由自绘视图完成。
    body_input: Entity<TextareaState>,
    link_text_input: Entity<InputState>,
    link_url_input: Entity<InputState>,
    /// 字体颜色 / 字体背景颜色的取色器（GPUI Kit 的 ColorPicker 组件状态）。
    text_color_picker: Entity<ColorPickerState>,
    background_color_picker: Entity<ColorPickerState>,
    panel: Panel,
    always_on_top: bool,
    /// 最近一帧的排版结果，鼠标事件据此做命中测试。
    layout: Rc<EditorLayout>,
    /// 编辑区左上角在窗口里的坐标，由画布每帧写入。
    content_origin: Rc<Cell<Point<Pixels>>>,
    /// 图片原始尺寸缓存（键为图片目标）。
    image_dims: HashMap<String, Option<(u32, u32)>>,
    drag_anchor: Option<usize>,
    /// 光标闪烁状态与图片查看弹层等窗口内瞬态状态。
    /// 图片查看弹层打开时铺满窗口，焦点移到弹层上，关闭后恢复正文焦点。
    pub(crate) image_viewer: Option<ViewerState>,
    viewer_focus: FocusHandle,
    /// 正文输入引擎当前是否持有焦点（由 Focus / Blur 事件维护）。
    body_focused: bool,
    /// 光标当前是否处于可见相位（闪烁用）。
    caret_visible: bool,
    /// 每次输入或移动光标都会递增，闪烁任务据此延后下一次相位切换。
    caret_epoch: u64,
    /// 上一帧看到的选区，用来发现键盘方向键等引起的选区移动。
    last_selection: Range<usize>,
    /// 窗口最近一次被移动 / 缩放后的边界，等待防抖后写入存储。
    pending_bounds: Option<WindowGeometry>,
    /// 边界变化计数：只有最后一次变化对应的防抖任务会真正落库。
    bounds_gen: u64,
    /// 当前已写入窗口（标题栏 / 任务栏）的标题，避免重复设置。
    window_title: String,
    /// 便签是否已在本窗口内通过 PIN 解锁（仅本次打开窗口期间有效）。
    unlocked_here: bool,
    /// 上一次看到的锁定状态，用来发现「别处重新锁定」并收回本窗口的解锁。
    was_locked: bool,
    /// 锁屏界面的 PIN 输入框与错误提示。
    unlock_input: Entity<InputState>,
    unlock_error: Option<String>,
    /// 待办提醒面板里的自定义日期 / 时间输入框。
    reminder_date_input: Entity<InputState>,
    reminder_time_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl NoteWindowView {
    pub fn new(
        store: Entity<NotesStore>,
        note_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let note = store.read(cx).note(&note_id).cloned();
        let initial_locked = note.as_ref().is_some_and(|note| note.locked);
        let title_value = if initial_locked {
            String::new()
        } else {
            note.as_ref().map(|note| note.title.clone()).unwrap_or_default()
        };
        let window_title = note
            .as_ref()
            .map(|note| note.display_title().to_string())
            .unwrap_or_else(|| UNTITLED.to_string());
        window.set_window_title(&window_title);
        let body_value = if initial_locked {
            String::new()
        } else {
            note.as_ref().map(|note| note.body.clone()).unwrap_or_default()
        };

        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("无标题便签"));
        title_input.update(cx, |state, cx| state.set_value(title_value, window, cx));

        let body_input = cx.new(|cx| TextareaState::new(window, cx));
        body_input.update(cx, |state, cx| state.set_value(body_value, window, cx));

        let unlock_input =
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("输入便签锁 PIN"));
        if initial_locked {
            unlock_input.update(cx, |state, cx| state.focus(window, cx));
        }
        let unlock_sub = cx.subscribe_in(
            &unlock_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.try_unlock(window, cx);
                }
            },
        );

        let reminder_date_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("2026-01-31"));
        let reminder_time_input = cx.new(|cx| InputState::new(window, cx).placeholder("09:30"));
        let tomorrow = Local::now().date_naive() + chrono::Days::new(1);
        reminder_date_input.update(cx, |state, cx| {
            state.set_value(tomorrow.format("%Y-%m-%d").to_string(), window, cx);
        });
        reminder_time_input.update(cx, |state, cx| {
            state.set_value("09:00".to_string(), window, cx);
        });

        let link_text_input = cx.new(|cx| InputState::new(window, cx).placeholder("显示文字"));
        let link_url_input = cx.new(|cx| InputState::new(window, cx).placeholder("链接地址，如 gpui.rs"));
        let text_color_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(c(0x2B2622)));
        let background_color_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(c(0xFFF3B0)));

        let title_sub = cx.subscribe_in(
            &title_input,
            window,
            |this: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    let id = this.note_id.clone();
                    this.store.update(cx, |store, cx| {
                        store.set_title(&id, value, cx);
                    });
                }
            },
        );

        // 输入引擎里的文字变了（打字、删除、粘贴、撤销……）：按文本差异平移样式区间并保存。
        // 焦点事件用来维护光标闪烁的开关；选区 / 光标移动由后面的 observe 触发重绘。
        let body_sub = cx.subscribe_in(
            &body_input,
            window,
            |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let new_text = input.read(cx).value().to_string();
                    this.sync_body_text(new_text, cx);
                }
                InputEvent::PressEnter { secondary, .. } => {
                    // 回车后输入引擎已经在光标处插入了换行；若上一行是列表 / 待办 / 引用，
                    // 自动为新行补上同类前缀（有序列表序号 +1，空项再回车则退出该块）。
                    if !*secondary {
                        let value = input.read(cx).value().to_string();
                        let selection = input.read(cx).selected_range();
                        if selection.is_empty() {
                            if let Some(edit) =
                                richtext::continue_block_on_newline(&value, selection.start)
                            {
                                this.replace_text(edit.value, edit.selection, window, cx);
                            }
                        }
                    }
                }
                InputEvent::Focus => {
                    this.body_focused = true;
                    this.reset_caret_blink(cx);
                }
                InputEvent::Blur => {
                    this.body_focused = false;
                    this.caret_visible = true;
                    cx.notify();
                }
            },
        );

        // 输入引擎在方向键移动光标、拖选、内部光标相位变化时都会通知自己；
        // 监听它以便自绘的光标与选区能跟着重绘。
        let body_observe = cx.observe(&body_input, |_this, _input, cx| {
            cx.notify();
        });

        let link_url_sub = cx.subscribe_in(
            &link_url_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_link(window, cx);
                }
            },
        );

        let store_sub = cx.observe_in(&store, window, |this: &mut Self, _store, window, cx| {
            this.sync_from_store(window, cx);
            cx.notify();
        });

        // 取色器选中 / 拖动颜色：把颜色套用到正文选区（没有选区时插入占位文字再上色）。
        let text_color_sub = cx.subscribe_in(
            &text_color_picker,
            window,
            |this: &mut Self, _state, event: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    this.apply_picked_color(ColorKind::Text, hsla_to_hex(*color), window, cx);
                }
            },
        );
        let background_color_sub = cx.subscribe_in(
            &background_color_picker,
            window,
            |this: &mut Self, _state, event: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    this.apply_picked_color(ColorKind::Background, hsla_to_hex(*color), window, cx);
                }
            },
        );
        let text_color_observe = cx.observe(&text_color_picker, |_this, _state, cx| cx.notify());
        let background_color_observe =
            cx.observe(&background_color_picker, |_this, _state, cx| cx.notify());

        // 窗口移动或缩放：记录新边界，停顿后写入该便签的记录，下次打开时恢复。
        let bounds_sub = cx.observe_window_bounds(window, |this: &mut Self, window, cx| {
            this.on_bounds_changed(window, cx);
        });

        let weak_store = store.downgrade();
        let release_sub = cx.on_release(move |this, cx| {
            if let Some(store) = weak_store.upgrade() {
                let id = this.note_id.clone();
                let pending = this.pending_bounds;
                store.update(cx, |store, cx| {
                    // 关闭窗口时把还没落库的尺寸 / 位置立刻保存，再注销窗口登记。
                    if let Some(geometry) = pending {
                        store.set_window_geometry(&id, geometry, cx);
                    }
                    store.unregister_note_window(&id, cx);
                });
            }
        });

        // 光标闪烁：正文聚焦时每半个周期切换一次显隐；刚输入或点击过则先保持可见。
        let mut seen_epoch = 0u64;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(CARET_BLINK_INTERVAL_MS))
                    .await;
                let updated = this.update(cx, |this, cx| {
                    if !this.body_focused {
                        this.caret_visible = true;
                        seen_epoch = this.caret_epoch;
                        return;
                    }
                    if this.caret_epoch != seen_epoch {
                        seen_epoch = this.caret_epoch;
                        this.caret_visible = true;
                        cx.notify();
                        return;
                    }
                    this.caret_visible = !this.caret_visible;
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            store,
            note_id,
            title_input,
            body_input,
            link_text_input,
            link_url_input,
            text_color_picker,
            background_color_picker,
            panel: Panel::None,
            always_on_top: false,
            layout: Rc::new(EditorLayout::empty()),
            content_origin: Rc::new(Cell::new(point(px(0.), px(0.)))),
            image_dims: HashMap::new(),
            drag_anchor: None,
            image_viewer: None,
            viewer_focus: cx.focus_handle(),
            body_focused: false,
            caret_visible: true,
            caret_epoch: 0,
            last_selection: 0..0,
            pending_bounds: None,
            bounds_gen: 0,
            window_title,
            unlocked_here: false,
            was_locked: initial_locked,
            unlock_input,
            unlock_error: None,
            reminder_date_input,
            reminder_time_input,
            _subscriptions: vec![
                title_sub,
                body_sub,
                body_observe,
                link_url_sub,
                store_sub,
                unlock_sub,
                text_color_sub,
                background_color_sub,
                text_color_observe,
                background_color_observe,
                bounds_sub,
                release_sub,
            ],
        }
    }

    /// 窗口移动或缩放后调用：把最新的位置与尺寸记下来，稍等片刻再写数据库，
    /// 避免拖动过程中每一帧都落库。
    fn on_bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = window.bounds();
        let geometry = WindowGeometry {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
        };
        // 启动瞬间或最小化时可能出现异常的零尺寸，忽略掉。
        if geometry.width < 50. || geometry.height < 50. {
            return;
        }
        if self.pending_bounds == Some(geometry) {
            return;
        }
        self.pending_bounds = Some(geometry);
        self.bounds_gen = self.bounds_gen.wrapping_add(1);
        let generation = self.bounds_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.bounds_gen == generation {
                    this.flush_pending_bounds(cx);
                }
            });
        })
        .detach();
        // 最大化 / 还原等由窗口管理器触发的尺寸变化也要刷新标题栏按钮图标。
        cx.notify();
    }

    fn flush_pending_bounds(&mut self, cx: &mut Context<Self>) {
        let Some(geometry) = self.pending_bounds.take() else {
            return;
        };
        let id = self.note_id.clone();
        self.store.update(cx, |store, cx| {
            store.set_window_geometry(&id, geometry, cx);
        });
    }

    /// 让标题栏 / 任务栏上的标题跟着便签标题走；标题为空时显示“无标题便签”。
    fn sync_window_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self
            .store
            .read(cx)
            .note(&self.note_id)
            .map(|note| note.display_title().to_string())
            .unwrap_or_else(|| UNTITLED.to_string());
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    fn sync_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_window_title(window, cx);
        let Some(note) = self.store.read(cx).note(&self.note_id).cloned() else {
            self.image_viewer = None;
            return;
        };
        if note.trashed {
            self.image_viewer = None;
            return;
        }
        // 别处（主窗口）重新锁定：收回本窗口的解锁状态，回到锁屏。
        if note.locked && !self.was_locked {
            self.unlocked_here = false;
            self.unlock_error = None;
            self.image_viewer = None;
        }
        self.was_locked = note.locked;
        // 锁屏时不让标题与正文留在输入引擎里，避免任何途径读到内容。
        let hidden = note.locked && !self.unlocked_here;
        let title_value: String = if hidden { String::new() } else { note.title.clone() };
        let body_value: String = if hidden { String::new() } else { note.body.clone() };
        if self.title_input.read(cx).value().to_string() != title_value {
            self.title_input
                .update(cx, |state, cx| state.set_value(title_value, window, cx));
        }
        if self.body_input.read(cx).value().to_string() != body_value {
            self.body_input
                .update(cx, |state, cx| state.set_value(body_value, window, cx));
        }
    }

    /// 校验锁屏里输入的 PIN，成功后在同一窗口内解锁并载入内容。
    fn try_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pin = self.unlock_input.read(cx).value().to_string();
        if pin.is_empty() {
            self.unlock_error = Some("请输入 PIN。".to_string());
            self.unlock_input.update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
            return;
        }
        if self.store.read(cx).verify_lock_pin(&pin) {
            self.unlocked_here = true;
            self.unlock_error = None;
            self.unlock_input.update(cx, |state, cx| {
                state.set_value("", window, cx);
            });
            self.sync_from_store(window, cx);
            self.focus_body(window, cx);
            cx.notify();
        } else {
            self.unlock_error = Some("PIN 不正确，请重试。".to_string());
            self.unlock_input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
            cx.notify();
        }
    }

    /// 便签窗口顶栏的锁定按钮：未锁定时加锁；已解锁时重新锁定；锁屏时聚焦 PIN 输入框。
    fn toggle_lock_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locked = self
            .store
            .read(cx)
            .note(&self.note_id)
            .is_some_and(|note| note.locked);
        if locked {
            if self.unlocked_here {
                self.unlocked_here = false;
                self.unlock_error = None;
                self.image_viewer = None;
                self.drag_anchor = None;
                self.sync_from_store(window, cx);
                self.unlock_input.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    state.focus(window, cx);
                });
                window.push_notification(
                    Notification::success("便签已重新锁定，需要再次输入 PIN 才能查看。")
                        .title("便签锁"),
                    cx,
                );
                cx.notify();
            } else {
                self.unlock_input.update(cx, |state, cx| state.focus(window, cx));
            }
            return;
        }
        if !self.store.read(cx).has_lock_pin() {
            window.push_notification(
                Notification::error(
                    "还没有设置便签锁 PIN，请先到主窗口「设置 → 便签锁」中设置。",
                )
                .title("无法锁定便签"),
                cx,
            );
            return;
        }
        let id = self.note_id.clone();
        self.store.update(cx, |store, cx| {
            store.set_note_locked(&id, true, cx);
        });
        self.unlocked_here = false;
        self.unlock_error = None;
        self.drag_anchor = None;
        self.image_viewer = None;
        self.unlock_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        window.push_notification(
            Notification::success("已锁定该便签，下次打开需要输入 PIN。").title("便签锁"),
            cx,
        );
        cx.notify();
    }

    /// 输入引擎的正文变化后，同步样式区间与存储。
    fn sync_body_text(&mut self, new_text: String, cx: &mut Context<Self>) {
        self.commit_body(new_text, cx);
        self.reset_caret_blink(cx);
    }

    /// 把新正文写回存储，并按文本差异平移已有的样式区间。
    ///
    /// 工具按钮先用 [`Self::replace_text`] 改文字、再改样式，而输入引擎的
    /// `Change` 事件可能在之后才送达；这里同步写入后，迟到的 `Change`
    /// 会发现正文已经一致而直接忽略，样式不会错位。
    fn commit_body(&mut self, new_text: String, cx: &mut Context<Self>) {
        let Some((old_text, old_styles)) = self
            .store
            .read(cx)
            .note(&self.note_id)
            .map(|note| (note.body.clone(), note.styles.clone()))
        else {
            return;
        };
        if old_text != new_text {
            let new_styles = richtext::shift_styles(&old_styles, &old_text, &new_text);
            let id = self.note_id.clone();
            self.store.update(cx, |store, cx| {
                store.set_doc(&id, new_text, new_styles, cx);
            });
        }
    }

    // ---------- 编辑辅助 ----------

    fn focus_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.body_input.update(cx, |state, cx| state.focus(window, cx));
    }

    fn selected_range(&self, cx: &App) -> Range<usize> {
        self.body_input.read(cx).selected_range()
    }

    /// 立刻让光标处于可见状态，并推迟下一次闪烁切换（输入、点击后都调用）。
    fn reset_caret_blink(&mut self, cx: &mut Context<Self>) {
        self.caret_visible = true;
        self.caret_epoch = self.caret_epoch.wrapping_add(1);
        cx.notify();
    }

    fn set_selection(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.body_input.read(cx).value().len();
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        self.body_input.update(cx, |state, cx| {
            state.set_selected_range(start..end, cx);
            state.focus(window, cx);
        });
        self.reset_caret_blink(cx);
    }

    /// 用新全文替换正文（进入撤销栈），并设置新的选区与焦点。
    fn replace_text(
        &mut self,
        new_text: String,
        selection: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_len = self.body_input.read(cx).value().len();
        self.body_input.update(cx, |state, cx| {
            state.set_selected_range(0..old_len, cx);
            state.replace(new_text.clone(), window, cx);
            state.set_selected_range(selection, cx);
            state.focus(window, cx);
        });
        // 立即把新正文写入存储，紧随其后的样式修改才能作用在正确的区间上。
        self.commit_body(new_text, cx);
        self.reset_caret_blink(cx);
    }

    /// 只更新样式区间（不改文字）。
    fn update_styles(&mut self, f: impl FnOnce(&[StyleSpan]) -> Vec<StyleSpan>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, old)) = self
            .store
            .read(cx)
            .note(&self.note_id)
            .map(|note| (note.body.clone(), note.styles.clone()))
        else {
            return;
        };
        let next = richtext::sanitize_styles(f(&old), &text);
        let id = self.note_id.clone();
        self.store.update(cx, |store, cx| {
            store.set_doc(&id, text, next, cx);
        });
        self.focus_body(window, cx);
        cx.notify();
    }

    /// 把 `start` 处插入 `inserted`，返回新全文与插入内容的字节区间。
    fn insertion(text: &str, start: usize, inserted: &str) -> (String, Range<usize>) {
        let start = start.min(text.len());
        let mut new_text = String::with_capacity(text.len() + inserted.len());
        new_text.push_str(&text[..start]);
        new_text.push_str(inserted);
        new_text.push_str(&text[start..]);
        let range = start..start + inserted.len();
        (new_text, range)
    }

    // ---------- 富文本格式化 ----------

    fn apply_flag(
        &mut self,
        flag: StyleFlag,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, sel) = {
            let state = self.body_input.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        if sel.is_empty() {
            // 没有选中文字：插入一段占位文字并选中它，用户直接打字即可替换（样式保留）。
            let (new_text, range) = Self::insertion(&text, sel.start, placeholder);
            self.replace_text(new_text, range.clone(), window, cx);
            self.update_styles(|styles| richtext::set_style_flag(styles, range, flag, true), window, cx);
        } else {
            self.update_styles(|styles| richtext::toggle_style(styles, sel, flag), window, cx);
        }
    }

    /// 把取色器选中的颜色套用到正文选区。
    ///
    /// 没有选区时先插入一段占位文字并选中它，用户直接打字即可替换（颜色保留）。
    fn apply_picked_color(&mut self, kind: ColorKind, hex: u32, window: &mut Window, cx: &mut Context<Self>) {
        let (text, sel) = {
            let state = self.body_input.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        if sel.is_empty() {
            let placeholder = match kind {
                ColorKind::Text => "彩色文字",
                ColorKind::Background => "高亮文字",
            };
            let (new_text, range) = Self::insertion(&text, sel.start, placeholder);
            self.replace_text(new_text, range.clone(), window, cx);
            self.update_styles(|styles| richtext::set_color(styles, range, kind, hex), window, cx);
        } else {
            self.update_styles(|styles| richtext::set_color(styles, sel, kind, hex), window, cx);
        }
    }

    fn apply_block(&mut self, kind: BlockKind, window: &mut Window, cx: &mut Context<Self>) {
        let (text, sel) = {
            let state = self.body_input.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        let edit = richtext::apply_block_prefix(&text, sel, kind);
        self.replace_text(edit.value, edit.selection, window, cx);
    }

    // ---------- 工具栏快捷键 ----------

    /// 快捷键只作用于正在编辑的正文：焦点在标题或链接输入框时不响应，
    /// 避免误把占位文字插进正文。
    fn body_focused(&self, window: &Window, cx: &App) -> bool {
        self.body_input.read(cx).focus_handle(cx).is_focused(window)
    }

    fn on_format_bold(&mut self, _: &FormatBold, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_flag(StyleFlag::Bold, "加粗文字", window, cx);
    }

    fn on_format_italic(&mut self, _: &FormatItalic, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_flag(StyleFlag::Italic, "斜体文字", window, cx);
    }

    fn on_format_underline(
        &mut self,
        _: &FormatUnderline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_flag(StyleFlag::Underline, "下划线文字", window, cx);
    }

    fn on_format_strike(&mut self, _: &FormatStrike, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_flag(StyleFlag::Strike, "删除线文字", window, cx);
    }

    fn on_format_todo(&mut self, _: &FormatTodo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_block(BlockKind::Todo, window, cx);
    }

    fn on_format_bullet(&mut self, _: &FormatBullet, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_block(BlockKind::Bullet, window, cx);
    }

    fn on_format_ordered(&mut self, _: &FormatOrdered, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_block(BlockKind::Ordered, window, cx);
    }

    fn on_format_quote(&mut self, _: &FormatQuote, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.apply_block(BlockKind::Quote, window, cx);
    }

    fn on_open_link_panel(&mut self, _: &OpenLinkPanel, window: &mut Window, cx: &mut Context<Self>) {
        if !self.body_focused(window, cx) {
            return;
        }
        self.open_link_panel(window, cx);
    }

    fn on_toggle_text_color(
        &mut self,
        _: &ToggleTextColor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.body_focused(window, cx) {
            return;
        }
        let picker = self.text_color_picker.clone();
        let open = picker.read(cx).is_open();
        picker.update(cx, |state, cx| state.set_open(!open, cx));
    }

    fn on_toggle_highlight(
        &mut self,
        _: &ToggleHighlight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.body_focused(window, cx) {
            return;
        }
        let picker = self.background_color_picker.clone();
        let open = picker.read(cx).is_open();
        picker.update(cx, |state, cx| state.set_open(!open, cx));
    }

    fn on_insert_image(&mut self, _: &InsertImage, window: &mut Window, cx: &mut Context<Self>) {
        // 图片查看弹层打开时快捷键只由弹层处理，不往正文插图片。
        if self.image_viewer.is_some() {
            return;
        }
        self.insert_image(window, cx);
    }

    // ---------- 图片查看弹层 ----------

    /// 在便签窗口内打开图片查看弹层（位于标题栏下方的模态遮罩，不新开窗口）。
    fn open_image_viewer(
        &mut self,
        gallery: Vec<GalleryItem>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(viewer) = ViewerState::new(gallery, index, self.viewer_focus.clone()) {
            self.image_viewer = Some(viewer);
            window.focus(&self.viewer_focus, cx);
            cx.notify();
        }
    }

    /// 双击图片时收集当前便签里所有图片组成画廊，并定位到命中的那张打开弹层。
    fn open_image_viewer_at(
        &mut self,
        pos_x: Pixels,
        pos_y: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let origin = self.content_origin.get();
        let x = pos_x - origin.x;
        let y = pos_y - origin.y;
        if x < px(0.) || y < px(0.) {
            return false;
        }
        let layout = self.layout.clone();
        let images_dir = self.store.read(cx).images_dir().to_path_buf();
        let mut gallery: Vec<GalleryItem> = Vec::new();
        let mut hit_index: Option<usize> = None;
        for row in &layout.rows {
            let RowKind::Image {
                target,
                alt,
                width,
                height,
                left,
                missing: false,
            } = &row.kind
            else {
                continue;
            };
            let index = gallery.len();
            let path = images::resolve_target(&images_dir, target);
            let dims = self.image_dims.get(target).copied().flatten();
            let title = if alt.trim().is_empty() {
                let name = target.strip_prefix(images::IMAGE_PREFIX).unwrap_or(target);
                name.rsplit('/').next().unwrap_or(name).to_string()
            } else {
                alt.clone()
            };
            gallery.push(GalleryItem { path, title, dims });
            if hit_index.is_none()
                && y >= row.y
                && y <= row.y + px(*height)
                && x >= px(*left)
                && x <= px(*left + *width)
            {
                hit_index = Some(index);
            }
        }
        let Some(index) = hit_index else {
            return false;
        };
        self.open_image_viewer(gallery, index, window, cx);
        true
    }

    /// 关闭图片查看弹层，并把焦点还给正文。
    pub(crate) fn close_image_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_viewer.take().is_some() {
            self.focus_body(window, cx);
            cx.notify();
        }
    }

    fn open_link_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Panel::Link {
            self.panel = Panel::None;
            cx.notify();
            return;
        }
        let (text, range) = {
            let state = self.body_input.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        let selected = text
            .get(range)
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.link_text_input
            .update(cx, |state, cx| state.set_value(selected, window, cx));
        self.link_url_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.panel = Panel::Link;
        self.link_url_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn apply_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = richtext::normalize_url(&self.link_url_input.read(cx).value().to_string());
        if url.is_empty() {
            self.link_url_input
                .update(cx, |state, cx| state.focus(window, cx));
            return;
        }
        let label = self.link_text_input.read(cx).value().to_string();
        let label = label.trim().to_string();
        let (text, sel) = {
            let state = self.body_input.read(cx);
            (state.value().to_string(), state.selected_range())
        };
        self.panel = Panel::None;

        if sel.is_empty() {
            let label = if label.is_empty() { "链接文字".to_string() } else { label };
            let (new_text, range) = Self::insertion(&text, sel.start, &label);
            self.replace_text(new_text, range.clone(), window, cx);
            self.update_styles(|styles| richtext::set_link(styles, range, Some(&url)), window, cx);
            return;
        }

        let selected = text.get(sel.clone()).unwrap_or("").to_string();
        if label.is_empty() || label == selected {
            self.update_styles(|styles| richtext::set_link(styles, sel, Some(&url)), window, cx);
        } else {
            let range = sel.start..sel.start + label.len();
            let new_text = format!("{}{}{}", &text[..sel.start], label, &text[sel.end..]);
            self.replace_text(new_text, range.clone(), window, cx);
            self.update_styles(|styles| richtext::set_link(styles, range, Some(&url)), window, cx);
        }
    }

    /// 通过文件对话框选择一张图片，复制到数据目录后插入正文。
    fn insert_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = rfd::FileDialog::new()
            .set_title("选择要插入的图片")
            .add_filter(
                "图片",
                &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "ico", "tif", "tiff"],
            )
            .pick_file();
        let Some(path) = picked else {
            return;
        };
        let alt = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("图片")
            .to_string();
        let imported = self.store.update(cx, |store, cx| store.import_image(path, cx));
        match imported {
            Ok(file_name) => {
                let (value, range) = {
                    let state = self.body_input.read(cx);
                    (state.value().to_string(), state.selected_range())
                };
                let edit = richtext::apply_image(&value, range, &alt, &file_name);
                self.panel = Panel::None;
                self.replace_text(edit.value, edit.selection, window, cx);
            }
            Err(err) => {
                window.push_notification(Notification::error(err).title("插入图片失败"), cx);
            }
        }
    }

    fn toggle_todo_line(&mut self, line_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.body_input.read(cx).value().to_string();
        let sel = self.body_input.read(cx).selected_range();
        if let Some(new_body) = richtext::toggle_todo_at_line(&body, line_index) {
            self.replace_text(new_body, sel, window, cx);
        }
    }

    fn toggle_always_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.always_on_top = !self.always_on_top;
        set_always_on_top(window, self.always_on_top);
        cx.notify();
    }

    // ---------- 鼠标命中 ----------

    /// 窗口坐标 → 正文里的字节位置（相对内容区坐标）。
    fn index_at(&self, pos_x: Pixels, pos_y: Pixels) -> usize {
        let origin = self.content_origin.get();
        self.layout
            .point_to_index(pos_x - origin.x, pos_y - origin.y)
    }

    /// 点击位置是否落在某个待办复选框上，返回所在行号。
    fn todo_hit_at(&self, pos_x: Pixels, pos_y: Pixels) -> Option<usize> {
        let origin = self.content_origin.get();
        let x = pos_x - origin.x;
        let y = pos_y - origin.y;
        if x < px(0.) || y < px(0.) {
            return None;
        }
        for row in &self.layout.rows {
            if y >= row.y && y < row.y + row.height {
                if let RowKind::Todo {
                    line_index,
                    first: true,
                    ..
                } = row.kind
                {
                    if x < row.indent {
                        return Some(line_index);
                    }
                }
                return None;
            }
        }
        None
    }

    fn link_at(&self, index: usize, cx: &App) -> Option<String> {
        let note = self.store.read(cx).note(&self.note_id)?;
        note.styles
            .iter()
            .find(|span| span.start <= index && index < span.end)
            .and_then(|span| span.style.link.clone())
    }

    // ---------- 渲染：标题栏与工具栏 ----------

    fn render_header(
        &self,
        p: &Palette,
        paper: Paper,
        scale_factor: f32,
        maximized: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on_top = self.always_on_top;
        let dark = p.is_dark;
        let locked_now = self
            .store
            .read(cx)
            .note(&self.note_id)
            .is_some_and(|note| note.locked);
        let unlocked_here = self.unlocked_here;
        let (categories, current) = {
            let store = self.store.read(cx);
            (
                store.categories().to_vec(),
                store
                    .note(&self.note_id)
                    .map(|note| note.category.clone())
                    .unwrap_or_default(),
            )
        };
        let current_is_uncategorized =
            current.is_empty() || !categories.iter().any(|name| name == &current);
        let current_label = if current_is_uncategorized {
            UNCATEGORIZED.to_string()
        } else {
            current.clone()
        };
        let current_dot = if current_is_uncategorized {
            paper.muted
        } else {
            category_color(&current, dark)
        };
        let current_color = self
            .store
            .read(cx)
            .note(&self.note_id)
            .map(|note| note.color)
            .unwrap_or_default();

        // 顶部分组按钮：只展示当前分组，点击弹出全部分组供切换。
        let store_for_pick = self.store.clone();
        let note_id_for_pick = self.note_id.clone();
        let list_palette = *p;
        let list_categories = categories.clone();
        let list_current = current.clone();
        let category_popover = Popover::new("note-category-popover")
            .anchor(Anchor::TopLeft)
            .offset(px(6.))
            .trigger(CategoryTrigger {
                label: current_label.into(),
                dot_color: current_dot,
                paper,
                dark,
                open: false,
            })
            .content(move |_state, _window, cx| {
                let popover = cx.entity().downgrade();
                let mut list = v_flex().w(px(178.)).p(px(4.)).gap(px(2.));
                let current_uncategorized = list_current.is_empty()
                    || !list_categories.iter().any(|name| name == &list_current);
                let option_count = list_categories.len() + 1;
                for index in 0..option_count {
                    let (label, value, dot_color, selected) = if index < list_categories.len() {
                        let name = &list_categories[index];
                        (
                            name.clone(),
                            name.clone(),
                            category_color(name, dark),
                            list_current == *name,
                        )
                    } else {
                        (
                            UNCATEGORIZED.to_string(),
                            String::new(),
                            list_palette.muted,
                            current_uncategorized,
                        )
                    };
                    let store = store_for_pick.clone();
                    let note_id = note_id_for_pick.clone();
                    let popover_for_click = popover.clone();
                    list = list.child(
                        h_flex()
                            .id(("note-category-option", index))
                            .h(px(30.))
                            .w_full()
                            .px(px(8.))
                            .gap(px(7.))
                            .rounded(px(7.))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                list_palette.accent_soft
                            } else {
                                list_palette.surface.opacity(0.)
                            })
                            .hover(move |style| {
                                style.bg(if selected {
                                    list_palette.accent_soft
                                } else {
                                    list_palette.surface_hover
                                })
                            })
                            .on_click(move |_, window, cx| {
                                store.update(cx, |store, cx| {
                                    store.set_category(&note_id, &value, cx);
                                });
                                let _ = popover_for_click
                                    .update(cx, |state, cx| state.dismiss(window, cx));
                            })
                            .child(dot(dot_color, 6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .font_weight(if selected { SEMIBOLD } else { MEDIUM })
                                    .text_color(if selected {
                                        list_palette.text
                                    } else {
                                        list_palette.text_soft
                                    })
                                    .child(label),
                            )
                            .child(if selected {
                                icon(IconName::Check, 13., list_palette.accent).into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    );
                }
                list.into_any_element()
            });

        // 顶栏颜色按钮：点开与分类同款的浮层，列出八种纸张配色供直接选择。
        let store_for_color = self.store.clone();
        let note_id_for_color = self.note_id.clone();
        let color_palette = *p;
        let color_popover = Popover::new("note-color-popover")
            .anchor(Anchor::TopLeft)
            .offset(px(6.))
            .trigger(ColorTrigger {
                paper,
                dark,
                open: false,
            })
            .content(move |_state, _window, cx| {
                let popover = cx.entity().downgrade();
                let mut list = v_flex().w(px(160.)).p(px(4.)).gap(px(2.));
                for (index, color) in NoteColor::ALL.into_iter().enumerate() {
                    let selected = current_color == color;
                    let swatch = crate::theme::paper(color, dark);
                    let store = store_for_color.clone();
                    let note_id = note_id_for_color.clone();
                    let popover_for_click = popover.clone();
                    list = list.child(
                        h_flex()
                            .id(("note-color-option", index))
                            .h(px(30.))
                            .w_full()
                            .px(px(8.))
                            .gap(px(8.))
                            .rounded(px(7.))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                color_palette.accent_soft
                            } else {
                                color_palette.surface.opacity(0.)
                            })
                            .hover(move |style| {
                                style.bg(if selected {
                                    color_palette.accent_soft
                                } else {
                                    color_palette.surface_hover
                                })
                            })
                            .on_click(move |_, window, cx| {
                                store.update(cx, |store, cx| {
                                    store.set_color(&note_id, color, cx);
                                });
                                let _ = popover_for_click
                                    .update(cx, |state, cx| state.dismiss(window, cx));
                            })
                            .child(
                                div()
                                    .size(px(15.))
                                    .rounded(px(4.))
                                    .flex_shrink_0()
                                    .bg(swatch.bg)
                                    .border_1()
                                    .border_color(swatch.accent.opacity(0.55)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .font_weight(if selected { SEMIBOLD } else { MEDIUM })
                                    .text_color(if selected {
                                        color_palette.text
                                    } else {
                                        color_palette.text_soft
                                    })
                                    .child(color.label()),
                            )
                            .child(if selected {
                                icon(IconName::Check, 13., color_palette.accent).into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    );
                }
                list.into_any_element()
            });

        let brand = h_flex()
            .id("note-window-brand")
            .h_full()
            .items_center()
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(4.))
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_move();
            })
            .child(logo_mark(18., scale_factor))
            .child(
                div()
                    .text_xs()
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(paper.ink.opacity(0.86))
                    .child("小纸条"),
            );

        let drag_spacer = div()
            .id("note-window-drag")
            .flex_1()
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_move();
            });

        let pin = header_button(
            cx,
            "note-window-pin",
            IconName::Pin,
            if on_top { "取消窗口置顶" } else { "置顶窗口" },
            on_top,
            paper,
            dark,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_always_on_top(window, cx);
        }));

        let minimize = header_button(cx, "note-window-minimize", IconName::Minus, "最小化", false, paper, dark)
            .on_click(|_, window, _| window.minimize_window());

        let maximize = header_button(
            cx,
            "note-window-maximize",
            if maximized {
                IconName::Minimize2
            } else {
                IconName::Maximize
            },
            if maximized { "还原窗口" } else { "最大化" },
            false,
            paper,
            dark,
        )
        .on_click(cx.listener(|_, _, window, cx| {
            toggle_maximize(window);
            cx.notify();
        }));

        let close = header_button(cx, "note-window-close", IconName::X, "关闭便签", false, paper, dark)
            .on_click(|_, window, _| window.remove_window());

        let (lock_icon, lock_tip) = if locked_now && !unlocked_here {
            (IconName::Lock, "便签已锁定")
        } else if locked_now {
            (IconName::LockOpen, "重新锁定便签")
        } else {
            (IconName::Lock, "锁定便签（隐藏正文与图片）")
        };
        let lock = header_button(
            cx,
            "note-window-lock",
            lock_icon,
            lock_tip,
            locked_now,
            paper,
            dark,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_lock_here(window, cx);
        }));

        h_flex()
            .h(px(38.))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .border_b_1()
            .border_color(paper.line.opacity(0.7))
            .child(brand)
            .child(category_popover)
            .child(color_popover)
            .child(drag_spacer)
            .child(
                h_flex()
                    .pr(px(6.))
                    .gap(px(2.))
                    .items_center()
                    .child(lock)
                    .child(pin)
                    .child(minimize)
                    .child(maximize)
                    .child(close),
            )
            .into_any_element()
    }

    fn render_toolbar(&self, p: &Palette, paper: Paper, cx: &mut Context<Self>) -> AnyElement {
        let dark = p.is_dark;
        let divider = || div().w(px(1.)).h(px(15.)).bg(paper.line.opacity(0.9)).mx(px(2.));

        h_flex()
            .h(px(38.))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .px(px(4.))
            .gap(px(0.))
            .border_b_1()
            .border_color(paper.line.opacity(0.6))
            .child(
                toolbar_button(cx, "rt-bold", IconName::Bold, "加粗", &FormatBold, false, paper, dark).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.apply_flag(StyleFlag::Bold, "加粗文字", window, cx);
                    }),
                ),
            )
            .child(
                toolbar_button(cx, "rt-italic", IconName::Italic, "斜体", &FormatItalic, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_flag(StyleFlag::Italic, "斜体文字", window, cx);
                    })),
            )
            .child(
                toolbar_button(cx, "rt-underline", IconName::Underline, "下划线", &FormatUnderline, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_flag(StyleFlag::Underline, "下划线文字", window, cx);
                    })),
            )
            .child(
                toolbar_button(cx, "rt-strike", IconName::Strikethrough, "删除线", &FormatStrike, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_flag(StyleFlag::Strike, "删除线文字", window, cx);
                    })),
            )
            .child(divider())
            .child(
                toolbar_button(cx, "rt-todo", IconName::ListTodo, "复选框", &FormatTodo, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_block(BlockKind::Todo, window, cx);
                    })),
            )
            .child(
                toolbar_button(cx, "rt-ul", IconName::List, "无序列表", &FormatBullet, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_block(BlockKind::Bullet, window, cx);
                    })),
            )
            .child(
                toolbar_button(cx, "rt-ol", IconName::ListOrdered, "有序列表", &FormatOrdered, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_block(BlockKind::Ordered, window, cx);
                    })),
            )
            .child(
                toolbar_button(cx, "rt-quote", IconName::Quote, "引用", &FormatQuote, false, paper, dark)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.apply_block(BlockKind::Quote, window, cx);
                    })),
            )
            .child(divider())
            .child(
                toolbar_button(
                    cx,
                    "rt-link",
                    IconName::Link,
                    "超链接",
                    &OpenLinkPanel,
                    self.panel == Panel::Link,
                    paper,
                    dark,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_link_panel(window, cx);
                })),
            )
            .child(color_picker_trigger(
                cx,
                "rt-color",
                &self.text_color_picker,
                IconName::Baseline,
                "字体颜色",
                &ToggleTextColor,
                paper,
                dark,
            ))
            .child(color_picker_trigger(
                cx,
                "rt-bg",
                &self.background_color_picker,
                IconName::Highlighter,
                "字体背景颜色",
                &ToggleHighlight,
                paper,
                dark,
            ))
            .child(
                toolbar_button(
                    cx,
                    "rt-image",
                    IconName::ImagePlus,
                    "插入图片（也可以直接粘贴图片）",
                    &InsertImage,
                    false,
                    paper,
                    dark,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.insert_image(window, cx);
                })),
            )
            .child(div().flex_1())
            .into_any_element()
    }

    fn render_link_panel(&self, paper: Paper, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w_full()
            .flex_shrink_0()
            .px(px(12.))
            .py(px(10.))
            .gap(px(8.))
            .bg(paper.line.opacity(0.32))
            .border_b_1()
            .border_color(paper.line.opacity(0.6))
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(div().w(px(112.)).child(Input::new(&self.link_text_input).small()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.link_url_input).small()),
                    ),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        Button::new("rt-link-cancel")
                            .ghost()
                            .small()
                            .compact()
                            .label("取消")
                            .on_click(cx.listener(|this: &mut Self, _, window, cx| {
                                this.panel = Panel::None;
                                this.focus_body(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rt-link-insert")
                            .primary()
                            .small()
                            .compact()
                            .icon(IconName::Check)
                            .label("插入链接")
                            .on_click(cx.listener(|this: &mut Self, _, window, cx| {
                                this.apply_link(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    // ---------- 渲染：正文（所见即所得编辑区） ----------

    fn render_content(
        &mut self,
        p: &Palette,
        paper: Paper,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = p.is_dark;
        let (note, images_dir) = {
            let store = self.store.read(cx);
            (
                store.note(&self.note_id).cloned(),
                store.images_dir().to_path_buf(),
            )
        };
        let Some(note) = note else {
            return div().into_any_element();
        };

        let title = Input::new(&self.title_input)
            .appearance(false)
            .w_full()
            .px(px(0.))
            .py(px(0.))
            .text_size(px(20.))
            .line_height(px(28.))
            .font_weight(FontWeight::BOLD);

        // 布局：按当前窗口宽度排版整篇便签。
        let text = note.body.clone();
        let styles = note.styles.clone();
        let viewport = window.viewport_size();
        let content_width = (viewport.width - px(32.) - px(12.)).max(px(140.));
        let colors = LayoutColors {
            ink: paper.ink,
            muted: paper.muted,
            link: if dark { c(0x8CC2F5) } else { c(0x2F6FD0) },
            highlight_ink: c(0x2B2622),
            accent: paper.accent,
            selection: paper.accent.opacity(if dark { 0.34 } else { 0.26 }),
            caret: paper.ink,
        };
        let family = ui_font_family();
        let mut resolver = ImageResolver {
            images_dir: &images_dir,
            cache: &mut self.image_dims,
        };
        let layout = Rc::new(editor::build_layout(
            window,
            &text,
            &styles,
            content_width,
            family,
            &colors,
            &mut resolver,
        ));
        self.layout = layout.clone();

        let selected = self.selected_range(cx);
        let focused = self.body_input.read(cx).focus_handle(cx).is_focused(window);
        // 用方向键、拖选等方式挪了光标：记录新选区并重新开始闪烁（先亮后灭）。
        if selected != self.last_selection {
            self.last_selection = selected.clone();
            self.caret_visible = true;
            self.caret_epoch = self.caret_epoch.wrapping_add(1);
        }
        let caret = if focused && self.caret_visible && selected.is_empty() {
            Some(selected.start)
        } else {
            None
        };

        // 绘制层：选区、文字、光标都由画布绘制。
        let origin_cell = self.content_origin.clone();
        let layout_for_canvas = layout.clone();
        let colors_for_canvas = colors.clone();
        let selection_for_canvas = Some(selected.clone());
        let text_len = text.len();
        let text_canvas = canvas(
            move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| {
                origin_cell.set(bounds.origin);
            },
            move |bounds: Bounds<Pixels>, _prepaint: (), window: &mut Window, cx: &mut App| {
                let state = PaintState {
                    colors: &colors_for_canvas,
                    selection: selection_for_canvas.clone(),
                    caret,
                    text_len,
                };
                editor::paint_layout(&layout_for_canvas, bounds, &state, window, cx);
            },
        )
        .absolute()
        .inset_0();

        // 鼠标层：点击定位光标、拖拽或双击选中文字、点复选框切换待办。
        // 悬停在正文上时显示文本光标（竖线），与标题输入框保持一致；
        // 待办复选框另有顶层热区（见下方 todo_hits），悬停时显示手型指针。
        let mouse_layer = div()
            .id("note-body-hit")
            .absolute()
            .inset_0()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this: &mut Self, event: &MouseDownEvent, window, cx| {
                    // 点在正文上由这里处理，阻止冒泡到外层，避免再触发「点空白跳到文末」。
                    cx.stop_propagation();
                    this.focus_body(window, cx);
                    if let Some(line_index) = this.todo_hit_at(event.position.x, event.position.y) {
                        this.drag_anchor = None;
                        this.toggle_todo_line(line_index, window, cx);
                        return;
                    }
                    if event.click_count >= 2
                        && this.open_image_viewer_at(event.position.x, event.position.y, window, cx)
                    {
                        this.drag_anchor = None;
                        return;
                    }
                    let index = this.index_at(event.position.x, event.position.y);
                    if event.modifiers.control {
                        if let Some(url) = this.link_at(index, cx) {
                            cx.open_url(&url);
                            return;
                        }
                    }
                    if event.click_count >= 2 {
                        let text = this.body_input.read(cx).value().to_string();
                        let range = word_range(&text, index);
                        this.drag_anchor = Some(range.start);
                        this.set_selection(range, window, cx);
                    } else {
                        this.drag_anchor = Some(index);
                        this.set_selection(index..index, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(
                |this: &mut Self, event: &MouseMoveEvent, window, cx| {
                    let Some(anchor) = this.drag_anchor else {
                        return;
                    };
                    if event.pressed_button.is_none() {
                        this.drag_anchor = None;
                        return;
                    }
                    let index = this.index_at(event.position.x, event.position.y);
                    let range = if index >= anchor {
                        anchor..index
                    } else {
                        index..anchor
                    };
                    this.set_selection(range, window, cx);
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this: &mut Self, _event: &MouseUpEvent, _window, _cx| {
                    this.drag_anchor = None;
                }),
            );

        // 图片、图片说明与待办复选框是叠加在画布上的真实元素。
        let mut overlays: Vec<AnyElement> = Vec::new();
        // 待办复选框的顶层点击热区：带手型指针，放在鼠标层之上。
        let mut todo_hits: Vec<AnyElement> = Vec::new();
        // 待办提醒铃铛 / 徽章：同样叠在鼠标层之上，才能正常点击。
        let mut reminder_hits: Vec<AnyElement> = Vec::new();
        let reminders = note.reminders.clone();
        for row in &layout.rows {
            match &row.kind {
                RowKind::Image {
                    target,
                    alt,
                    width,
                    height,
                    left,
                    missing: false,
                } => {
                    let path = images::resolve_target(&images_dir, target);
                    overlays.push(
                        div()
                            .absolute()
                            .left(px(*left))
                            .top(row.y)
                            .w(px(*width))
                            .h(px(*height))
                            .rounded(px(10.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(paper.line.opacity(0.7))
                            .child(
                                gpui_kit::img(path)
                                    .w(px(*width))
                                    .h(px(*height))
                                    .object_fit(gpui_kit::ObjectFit::Contain),
                            )
                            .into_any_element(),
                    );
                    if !alt.is_empty() {
                        overlays.push(
                            h_flex()
                                .absolute()
                                .left(px(*left))
                                .top(row.y + px(*height) + px(3.))
                                .w(px(*width))
                                .justify_center()
                                .text_size(px(11.))
                                .text_color(paper.muted)
                                .child(alt.clone())
                                .into_any_element(),
                        );
                    }
                }
                RowKind::Todo {
                    checked,
                    line_index,
                    first: true,
                    ..
                } => {
                    let line_index = *line_index;
                    let visible = row.height.min(px(editor::LINE_HEIGHT));
                    let top = row.y + (visible - px(17.)) / 2.;
                    overlays.push(
                        div()
                            .absolute()
                            .left(px(1.))
                            .top(top)
                            .child(icon(
                                if *checked {
                                    IconName::SquareCheck
                                } else {
                                    IconName::Square
                                },
                                17.,
                                if *checked { paper.accent } else { paper.muted },
                            ))
                            .into_any_element(),
                    );
                    todo_hits.push(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(row.y)
                            .w(row.indent)
                            .h(row.height)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, window, cx| {
                                    cx.stop_propagation();
                                    this.drag_anchor = None;
                                    this.focus_body(window, cx);
                                    this.toggle_todo_line(line_index, window, cx);
                                }),
                            )
                            .into_any_element(),
                    );
                    // 未勾选的待办在行尾提供提醒铃铛：已设提醒时显示铃铛与时间。
                    if !*checked {
                        if let Some((_, todo_text)) = richtext::todo_at_line(&text, line_index) {
                            if !todo_text.is_empty() {
                                let existing =
                                    reminders.iter().find(|item| item.text == todo_text);
                                let bell = self.render_reminder_popover(
                                    line_index,
                                    &todo_text,
                                    existing,
                                    paper,
                                    p,
                                    cx,
                                );
                                reminder_hits.push(
                                    div()
                                        .absolute()
                                        .right(px(0.))
                                        .top(row.y + (visible - px(22.)) / 2.)
                                        .child(bell)
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // 隐藏的输入引擎：1×1 像素、完全透明，只负责接收键盘与输入法。
        let store_for_paste = self.store.clone();
        let body_for_paste = self.body_input.clone();
        let view_for_paste = cx.entity().downgrade();
        let paste_handler = move |item: &ClipboardItem, window: &mut Window, cx: &mut App| -> bool {
            let mut from_image: Option<(Vec<u8>, String)> = None;
            let mut from_file: Option<(PathBuf, String)> = None;
            for entry in &item.entries {
                match entry {
                    ClipboardEntry::Image(image) => {
                        from_image = Some((
                            image.bytes.clone(),
                            image.format.extension().to_string(),
                        ));
                        break;
                    }
                    ClipboardEntry::ExternalPaths(paths) => {
                        if let Some(path) = paths
                            .paths()
                            .iter()
                            .find(|path| images::supported_extension(path).is_some())
                        {
                            let alt = path
                                .file_stem()
                                .and_then(|stem| stem.to_str())
                                .unwrap_or("图片")
                                .to_string();
                            from_file = Some((path.clone(), alt));
                            break;
                        }
                    }
                    ClipboardEntry::String(_) => {}
                }
            }

            let imported: Result<(String, String), String> =
                if let Some((bytes, ext)) = from_image {
                    store_for_paste
                        .update(cx, |store, cx| {
                            store.import_image_bytes(&bytes, &ext, "剪贴板图片", cx)
                        })
                        .map(|name| (name, "剪贴板图片".to_string()))
                } else if let Some((path, alt)) = from_file {
                    store_for_paste
                        .update(cx, |store, cx| store.import_image(path, cx))
                        .map(|name| (name, alt))
                } else {
                    return false;
                };

            match imported {
                Ok((file_name, alt)) => {
                    let value = body_for_paste.read(cx).value().to_string();
                    let range = body_for_paste.read(cx).selected_range();
                    let edit = richtext::apply_image(&value, range, &alt, &file_name);
                    let selection = edit.selection.clone();
                    let new_value = edit.value;
                    let committed = new_value.clone();
                    body_for_paste.update(cx, |state, cx| {
                        state.set_selected_range(0..new_value.len(), cx);
                        state.replace(new_value, window, cx);
                        state.set_selected_range(selection, cx);
                    });
                    // 剪贴板回调里输入引擎的 Change 事件未必送达，这里直接把新正文写回存储。
                    let _ = view_for_paste.update(cx, |this, cx| {
                        this.panel = Panel::None;
                        this.commit_body(committed, cx);
                        cx.notify();
                    });
                    true
                }
                Err(err) => {
                    window.push_notification(Notification::error(err).title("插入图片失败"), cx);
                    true
                }
            }
        };
        let hidden_input = div()
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .size(px(1.))
            .overflow_hidden()
            .opacity(0.)
            .child(
                Textarea::new(&self.body_input)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .px(px(0.))
                    .py(px(0.))
                    .on_paste(paste_handler),
            );

        let mut container = div()
            .relative()
            .flex_shrink_0()
            .w(content_width)
            .h(layout.total_height + px(18.))
            .child(text_canvas);
        for overlay in overlays {
            container = container.child(overlay);
        }
        // 鼠标层放在最上面：点击图片、复选框区域也由它统一定位光标或切换待办。
        container = container.child(mouse_layer);
        // 待办复选框热区再叠在鼠标层之上，悬停时显示手型指针并直接切换待办。
        for hit in todo_hits {
            container = container.child(hit);
        }
        // 待办提醒铃铛再叠在最上面，悬停时显示手型指针。
        for hit in reminder_hits {
            container = container.child(hit);
        }

        // 水平内边距由外层内容区统一提供（px(16.)），这里不再重复叠加，
        // 否则正文会相对标题多缩进一层，且超出按 viewport 计算的排版宽度被裁切。
        let scroll = div()
            .id("note-body-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(container);

        let body = div()
            .id("note-body-pane")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .mt(px(8.))
            .child(hidden_input)
            .child(scroll)
            // 点在正文内容下方的空白处：把光标放到全文末尾（最后一行最后一个字后面）。
            // 点在正文上的事件已在 mouse_layer 里阻止冒泡，不会走到这里。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    let end = this.body_input.read(cx).value().len();
                    this.set_selection(end..end, window, cx);
                }),
            );

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(16.))
            .pt(px(10.))
            .pb(px(4.))
            .child(title)
            .child(body)
            .into_any_element()
    }

    /// 待办行尾的提醒铃铛：未设提醒时显示淡色铃铛，已设提醒时显示「铃铛 + 时间」徽章。
    /// 点击弹出面板，可快速选择时间、自定义日期时间或移除提醒。
    fn render_reminder_popover(
        &self,
        line_index: usize,
        todo_text: &str,
        existing: Option<&Reminder>,
        paper: Paper,
        p: &Palette,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = *p;
        let store = self.store.clone();
        let note_id = self.note_id.clone();
        let text = todo_text.to_string();
        let label: SharedString = existing
            .map(|item| format_reminder_at(item.at, Local::now()))
            .unwrap_or_default()
            .into();
        let has_reminder = existing.is_some();
        let fired = existing.is_some_and(|item| item.fired);
        let date_input = self.reminder_date_input.clone();
        let time_input = self.reminder_time_input.clone();
        let dark = p.is_dark;
        Popover::new(("todo-reminder-popover", line_index))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .trigger(ReminderBellTrigger {
                label,
                has_reminder,
                fired,
                paper,
                dark,
                open: false,
            })
            .content(move |_state, _window, cx| {
                let popover = cx.entity().downgrade();
                let current = store.read(cx).note(&note_id).and_then(|note| {
                    note.reminders
                        .iter()
                        .find(|item| item.text == text)
                        .cloned()
                });
                let now = Local::now();
                let preview: String = {
                    let chars: Vec<char> = text.chars().collect();
                    if chars.len() > 14 {
                        format!("「{}…」", chars.into_iter().take(14).collect::<String>())
                    } else {
                        format!("「{text}」")
                    }
                };
                let mut panel = v_flex().w(px(252.)).p(px(10.)).gap(px(8.)).child(
                    v_flex()
                        .gap(px(2.))
                        .w_full()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(SEMIBOLD)
                                .text_color(palette.text)
                                .child("待办提醒"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.muted)
                                .child(preview),
                        ),
                );
                if let Some(rem) = &current {
                    panel = panel.child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .w_full()
                            .child(icon(
                                if rem.fired {
                                    IconName::BellCheck
                                } else {
                                    IconName::BellRing
                                },
                                13.,
                                if rem.fired {
                                    palette.muted
                                } else {
                                    palette.accent
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .text_color(palette.text)
                                    .child(format_reminder_at(rem.at, now)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(palette.muted)
                                    .child(if rem.fired { "已提醒" } else { "待提醒" }),
                            ),
                    );
                }
                // 快捷时间按钮
                let mut quick = h_flex().flex_wrap().gap(px(6.)).w_full();
                let options: [(&str, i64); 4] = [
                    ("10 分钟后", 10),
                    ("30 分钟后", 30),
                    ("1 小时后", 60),
                    ("明天 09:00", 0),
                ];
                for (index, (label, minutes)) in options.into_iter().enumerate() {
                    let store = store.clone();
                    let note_id = note_id.clone();
                    let text = text.clone();
                    let popover = popover.clone();
                    let option_id =
                        SharedString::from(format!("todo-reminder-quick-{line_index}-{index}"));
                    let hover_palette = palette;
                    quick = quick.child(
                        div()
                            .id(option_id)
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.surface)
                            .hover(move |style| style.bg(hover_palette.surface_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .text_color(palette.text_soft)
                            .child(label)
                            .on_click(move |_, window, cx| {
                                let at = if minutes > 0 {
                                    Some(Local::now() + chrono::Duration::minutes(minutes))
                                } else {
                                    let date = Local::now().date_naive() + chrono::Days::new(1);
                                    date.and_hms_opt(9, 0, 0)
                                        .and_then(|naive| naive.and_local_timezone(Local).single())
                                };
                                if let Some(at) = at {
                                    store.update(cx, |store, cx| {
                                        store.set_reminder(&note_id, &text, at, cx);
                                    });
                                    let _ = popover
                                        .update(cx, |state, cx| state.dismiss(window, cx));
                                }
                            }),
                    );
                }
                panel = panel.child(quick);
                // 自定义日期时间
                let date_for_click = date_input.clone();
                let time_for_click = time_input.clone();
                let store_for_set = store.clone();
                let note_for_set = note_id.clone();
                let text_for_set = text.clone();
                let popover_for_set = popover.clone();
                let set_button = Button::new(SharedString::from(format!(
                    "todo-reminder-set-{line_index}"
                )))
                .outline()
                .small()
                .h(px(28.))
                .label("设定")
                .on_click(move |_, window, cx| {
                    let date = date_for_click.read(cx).value().trim().to_string();
                    let time = time_for_click.read(cx).value().trim().to_string();
                    let parsed = chrono::NaiveDateTime::parse_from_str(
                        &format!("{date} {time}"),
                        "%Y-%m-%d %H:%M",
                    )
                    .ok()
                    .and_then(|naive| naive.and_local_timezone(Local).single());
                    match parsed {
                        Some(at) if at > Local::now() => {
                            store_for_set.update(cx, |store, cx| {
                                store.set_reminder(&note_for_set, &text_for_set, at, cx);
                            });
                            let _ = popover_for_set
                                .update(cx, |state, cx| state.dismiss(window, cx));
                        }
                        Some(_) => {
                            window.push_notification(
                                Notification::error("提醒时间需要晚于当前时间。")
                                    .title("提醒时间无效"),
                                cx,
                            );
                        }
                        None => {
                            window.push_notification(
                                Notification::error(
                                    "请按 2026-01-31 与 09:30 的格式填写日期和时间。",
                                )
                                .title("时间格式有误"),
                                cx,
                            );
                        }
                    }
                });
                panel = panel.child(
                    v_flex()
                        .gap(px(5.))
                        .w_full()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.muted)
                                .child("自定义日期与时间"),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .w_full()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&date_input).small().w_full()),
                                )
                                .child(
                                    div()
                                        .w(px(62.))
                                        .flex_shrink_0()
                                        .child(Input::new(&time_input).small().w_full()),
                                )
                                .child(set_button),
                        ),
                );
                if current.is_some() {
                    let store_for_rm = store.clone();
                    let note_for_rm = note_id.clone();
                    let text_for_rm = text.clone();
                    let popover_for_rm = popover.clone();
                    let rm_palette = palette;
                    panel = panel.child(
                        h_flex().w_full().justify_end().child(
                            div()
                                .id(SharedString::from(format!(
                                    "todo-reminder-remove-{line_index}"
                                )))
                                .h(px(24.))
                                .px(px(6.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .text_color(palette.danger)
                                .hover(move |style| style.bg(rm_palette.danger.opacity(0.12)))
                                .child("移除提醒")
                                .on_click(move |_, window, cx| {
                                    store_for_rm.update(cx, |store, cx| {
                                        store.remove_reminder(&note_for_rm, &text_for_rm, cx);
                                    });
                                    let _ = popover_for_rm
                                        .update(cx, |state, cx| state.dismiss(window, cx));
                                }),
                        ),
                    );
                }
                panel.into_any_element()
            })
            .into_any_element()
    }

    /// 便签已锁定时的解锁界面：锁形图标、提示文字、PIN 输入框与解锁按钮。
    fn render_lock_screen(&self, p: &Palette, paper: Paper, cx: &mut Context<Self>) -> AnyElement {
        let error = self.unlock_error.clone();
        let dark = p.is_dark;
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px(px(26.))
            .pb(px(24.))
            .child(
                div()
                    .size(px(56.))
                    .rounded(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(paper.accent.opacity(if dark { 0.24 } else { 0.14 }))
                    .child(icon(IconName::Lock, 26., paper.accent)),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(SEMIBOLD)
                    .text_color(paper.ink)
                    .child("此便签已锁定"),
            )
            .child(
                div()
                    .max_w(px(250.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(paper.muted)
                    .child("输入便签锁 PIN 后可查看与编辑内容；解锁只在本次打开窗口期间有效。"),
            )
            .child(
                h_flex()
                    .w_full()
                    .max_w(px(250.))
                    .mt(px(4.))
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.unlock_input).small().w_full()),
                    )
                    .child(
                        Button::new("note-unlock-submit")
                            .primary()
                            .small()
                            .h(px(30.))
                            .cursor_pointer()
                            .label("解锁")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.try_unlock(window, cx);
                            })),
                    ),
            )
            .when_some(error, |el, message| {
                el.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.danger)
                        .child(message),
                )
            })
            .child(
                div()
                    .max_w(px(260.))
                    .text_align(gpui_kit::TextAlign::Center)
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .text_color(paper.muted.opacity(0.85))
                    .child("忘记 PIN？可在主窗口「设置 → 便签锁」中修改 PIN 或关闭便签锁。"),
            )
            .into_any_element()
    }

    fn render_unavailable(
        &mut self,
        p: &Palette,
        paper: Paper,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let trashed = self
            .store
            .read(cx)
            .note(&self.note_id)
            .map(|note| note.trashed)
            .unwrap_or(false);
        let (title, description) = if trashed {
            (
                "这张便签已移到回收站",
                "可以在主窗口的回收站里恢复，恢复后它还会回到这个小窗口里。",
            )
        } else {
            (
                "这张便签已经不存在了",
                "它可能已经被彻底删除，关闭这个小窗口即可。",
            )
        };

        let open_main = Button::new("note-open-main")
            .outline()
            .small()
            .label("打开主窗口")
            .on_click(cx.listener(|this: &mut Self, _, _window, cx| {
                this.store.update(cx, |store, cx| {
                    store.activate_main_window(cx);
                });
            }));
        let close = Button::new("note-close-unavailable")
            .primary()
            .small()
            .label("关闭窗口")
            .on_click(|_, window, _| window.remove_window());

        v_flex()
            .size_full()
            .bg(paper.bg)
            .text_color(paper.ink)
            .child(self.render_header(p, paper, window.scale_factor(), window.is_maximized(), cx))
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .px(px(30.))
                    .gap_2()
                    .child(icon(IconName::CircleAlert, 30., p.muted))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(SEMIBOLD)
                            .text_color(paper.ink)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(paper.muted)
                            .text_center()
                            .line_height(px(19.))
                            .child(description),
                    )
                    .child(h_flex().gap_2().mt_2().child(open_main).child(close)),
            )
            .into_any_element()
    }
}

/// 双击选词：从字节位置向两侧扩展到同一段单词（中文按连续汉字处理）。
/// 把点击位置附近的「词」扩成一个选区：英文 / 数字按连续字符，中文取点中的那个字。
fn word_range(text: &str, index: usize) -> Range<usize> {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    let is_cjk = |ch: char| {
        matches!(
            ch as u32,
            0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F
        )
    };
    if let Some(ch) = text[index..].chars().next() {
        if is_cjk(ch) {
            return index..index + ch.len_utf8();
        }
    }
    let is_word = |ch: char| (ch.is_alphanumeric() && !is_cjk(ch)) || ch == '_' || ch == '-';
    let mut start = index;
    while start > 0 {
        let Some(prev) = text[..start].chars().next_back() else {
            break;
        };
        if is_word(prev) {
            start -= prev.len_utf8();
        } else {
            break;
        }
    }
    let mut end = index;
    while end < text.len() {
        let Some(next) = text[end..].chars().next() else {
            break;
        };
        if is_word(next) {
            end += next.len_utf8();
        } else {
            break;
        }
    }
    start..end
}

/// 待办行尾的提醒触发器：未设提醒时显示淡色小铃铛，已设提醒时显示「铃铛 + 时间」徽章。
#[derive(IntoElement)]
struct ReminderBellTrigger {
    label: SharedString,
    has_reminder: bool,
    fired: bool,
    paper: Paper,
    dark: bool,
    open: bool,
}

impl Selectable for ReminderBellTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for ReminderBellTrigger {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let paper = self.paper;
        let dark = self.dark;
        let icon_color = if self.fired {
            paper.muted
        } else if self.has_reminder || self.open {
            paper.accent
        } else {
            paper.muted.opacity(0.55)
        };
        let icon_name = if self.has_reminder {
            if self.fired {
                IconName::BellCheck
            } else {
                IconName::BellRing
            }
        } else {
            IconName::Bell
        };
        let base = h_flex()
            .h(px(22.))
            .rounded(px(11.))
            .px(px(if self.has_reminder { 6. } else { 4. }))
            .gap(px(4.))
            .items_center()
            .cursor_pointer()
            .border_1()
            .border_color(if self.has_reminder {
                paper.accent.opacity(if self.fired { 0.25 } else { 0.45 })
            } else {
                paper.line.opacity(0.)
            })
            .bg(if self.has_reminder {
                if self.fired {
                    paper.line.opacity(0.45)
                } else {
                    paper.accent.opacity(if dark { 0.26 } else { 0.15 })
                }
            } else {
                paper.bg.opacity(0.)
            })
            .hover(move |style| {
                style.bg(if self.has_reminder {
                    if self.fired {
                        paper.line.opacity(0.6)
                    } else {
                        paper.accent.opacity(if dark { 0.34 } else { 0.24 })
                    }
                } else {
                    paper.accent.opacity(if dark { 0.22 } else { 0.12 })
                })
            })
            .child(icon(icon_name, 12., icon_color));
        if self.has_reminder {
            base.child(
                div()
                    .text_size(px(10.5))
                    .text_color(if self.fired {
                        paper.muted
                    } else {
                        paper.accent
                    })
                    .child(self.label),
            )
        } else {
            base
        }
    }
}

/// 便签窗口标题栏里的颜色按钮：只显示调色盘图标，点击打开八种纸张配色的选择浮层。
#[derive(IntoElement)]
struct ColorTrigger {
    paper: Paper,
    dark: bool,
    open: bool,
}

impl Selectable for ColorTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for ColorTrigger {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let open_bg = self.paper.accent.opacity(if self.dark { 0.30 } else { 0.20 });
        let hover_bg = self.paper.accent.opacity(if self.dark { 0.30 } else { 0.20 });
        let idle_bg = self.paper.line.opacity(if self.dark { 0.42 } else { 0.55 });
        h_flex()
            .id("note-color-trigger")
            .ml(px(4.))
            .flex_shrink_0()
            .size(px(24.))
            .rounded(px(6.))
            .border_1()
            .border_color(if self.open {
                self.paper.accent.opacity(0.6)
            } else {
                self.paper.line.opacity(0.9)
            })
            .bg(if self.open { open_bg } else { idle_bg })
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |style| {
                style
                    .bg(hover_bg)
                    .border_color(self.paper.accent.opacity(0.6))
            })
            .child(icon(IconName::Palette, 14., self.paper.accent))
    }
}

/// 便签窗口标题栏右侧的窗口按钮（置顶 / 最小化 / 关闭）。
///
/// 显式指定悬停与激活底色、手型光标：未激活时悬停铺明显的墨色浅底，
/// 已激活（置顶）时使用强调色浅底 + 强调色图标。
fn header_button(
    cx: &App,
    id: &'static str,
    icon_name: IconName,
    tooltip: &'static str,
    active: bool,
    paper: Paper,
    dark: bool,
) -> Button {
    let idle_fg = paper.ink.opacity(0.72);
    let hover_bg = paper.ink.opacity(if dark { 0.22 } else { 0.12 });
    let press_bg = paper.accent.opacity(if dark { 0.38 } else { 0.26 });
    let tip = SharedString::from(tooltip);
    if active {
        let active_bg = paper.accent.opacity(if dark { 0.28 } else { 0.18 });
        let active_hover = paper.accent.opacity(if dark { 0.36 } else { 0.26 });
        let variant = ButtonCustomVariant::new(cx)
            .color(active_bg)
            .foreground(paper.accent)
            .hover(active_hover)
            .active(press_bg);
        Button::new(id)
            .custom(variant)
            .size(px(24.))
            .rounded(px(6.))
            .cursor_pointer()
            .tooltip(tip)
            .icon(icon(icon_name, 15., paper.accent))
    } else {
        let variant = ButtonCustomVariant::new(cx)
            .color(paper.ink.opacity(0.0))
            .foreground(idle_fg)
            .hover_foreground(paper.ink)
            .hover(hover_bg)
            .active(press_bg);
        Button::new(id)
            .custom(variant)
            .size(px(24.))
            .rounded(px(6.))
            .cursor_pointer()
            .tooltip(tip)
            .icon(icon(icon_name, 15., idle_fg))
    }
}

/// 把取色器给出的颜色转换成样式区间里保存的 `0xRRGGBB`（忽略透明度）。
fn hsla_to_hex(color: Hsla) -> u32 {
    let rgba: Rgba = color.into();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    (channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

/// 工具栏里的字体颜色 / 背景颜色按钮。
///
/// 按钮本身沿用工具栏统一的 25px 样式、悬停底色、手型光标与快捷键提示；
/// 点击后由 GPUI Kit 的 `ColorPicker` 组件在按钮下方弹出调色面板。
#[allow(clippy::too_many_arguments)]
fn color_picker_trigger(
    cx: &App,
    id: &'static str,
    state: &Entity<ColorPickerState>,
    icon_name: IconName,
    tooltip: &'static str,
    action: &dyn Action,
    paper: Paper,
    dark: bool,
) -> impl IntoElement + use<> {
    let open = state.read(cx).is_open();
    let state_for_click = state.clone();
    div()
        .relative()
        .w(px(25.))
        .h(px(25.))
        .child(
            // 不可见的 1×1 触发器：只用于让 ColorPicker 的弹层锚定在按钮下方。
            ColorPicker::new(state)
                .icon(icon(icon_name, 1., paper.ink.opacity(0.0)))
                .anchor(Anchor::TopLeft)
                .absolute()
                .left(px(12.))
                .top(px(25.))
                .size(px(1.)),
        )
        .child(
            toolbar_button(cx, id, icon_name, tooltip, action, open, paper, dark).on_click(
                move |_, _window, cx| {
                    state_for_click.update(cx, |state, cx| {
                        let next = !state.is_open();
                        state.set_open(next, cx);
                    });
                },
            ),
        )
}

fn toolbar_button(
    cx: &App,
    id: &'static str,
    icon_name: IconName,
    tooltip: &'static str,
    action: &dyn Action,
    active: bool,
    paper: Paper,
    dark: bool,
) -> Button {
    let button = if active {
        // 激活状态：实心强调色，与未激活按钮形成明显区分。
        let icon_fg = if dark { c(0x1F1712) } else { c(0xFFF9F3) };
        Button::new(id)
            .primary()
            .size(px(25.))
            .rounded(px(6.))
            .cursor_pointer()
            .icon(icon(icon_name, 19., icon_fg))
    } else {
        // 未激活：悬停时铺上明显的墨色/纸色混合底，鼠标变成手型。
        let idle_fg = paper.ink.opacity(0.78);
        let hover_bg = paper.ink.opacity(if dark { 0.22 } else { 0.12 });
        let press_bg = paper.accent.opacity(if dark { 0.38 } else { 0.26 });
        let variant = ButtonCustomVariant::new(cx)
            .color(paper.ink.opacity(0.0))
            .foreground(idle_fg)
            .hover_foreground(paper.ink)
            .hover(hover_bg)
            .active(press_bg);
        Button::new(id)
            .custom(variant)
            .size(px(25.))
            .rounded(px(6.))
            .cursor_pointer()
            .icon(icon(icon_name, 19., idle_fg))
    };
    // 悬停提示里顺带展示对应的快捷键。
    button.tooltip_with_action(SharedString::from(tooltip), action, None)
}

/// 便签窗口标题栏里的分组按钮：只显示当前便签所属分组，点击打开分组选择浮层。
#[derive(IntoElement)]
struct CategoryTrigger {
    label: SharedString,
    dot_color: Hsla,
    paper: Paper,
    dark: bool,
    open: bool,
}

impl Selectable for CategoryTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for CategoryTrigger {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let open_bg = self.paper.accent.opacity(if self.dark { 0.30 } else { 0.20 });
        let hover_bg = self.paper.accent.opacity(if self.dark { 0.30 } else { 0.20 });
        let idle_bg = self.paper.line.opacity(if self.dark { 0.42 } else { 0.55 });
        h_flex()
            .id("note-category-trigger")
            .flex_shrink_0()
            .h(px(22.))
            .px(px(7.))
            .gap(px(4.))
            .rounded(px(5.))
            .border_1()
            .border_color(if self.open {
                self.paper.accent.opacity(0.6)
            } else {
                self.paper.line.opacity(0.9)
            })
            .bg(if self.open { open_bg } else { idle_bg })
            .items_center()
            .cursor_pointer()
            .hover(move |style| {
                style
                    .bg(hover_bg)
                    .border_color(self.paper.accent.opacity(0.6))
            })
            .child(dot(self.dot_color, 5.))
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .font_weight(SEMIBOLD)
                    .text_color(self.paper.ink)
                    .child(self.label),
            )
            .child(icon(IconName::ChevronDown, 11., self.paper.muted))
    }
}

// ---------- 窗口创建 ----------

fn note_window_options(bounds: Bounds<Pixels>, title: String) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(NOTE_WINDOW_MIN_WIDTH), px(NOTE_WINDOW_MIN_HEIGHT))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        app_owns_titlebar_drag: true,
        kind: WindowKind::Normal,
        focus: true,
        show: true,
        is_movable: true,
        is_resizable: true,
        is_minimizable: true,
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some("com.xiaozhitiao.notes.note".to_string()),
        ..Default::default()
    }
}

/// 计算新便签窗口的默认位置：相对主窗口（或屏幕居中）依次错开。
pub fn next_note_origin(store: &NotesStore, main_bounds: Option<Bounds<Pixels>>, cx: &App) -> Point<Pixels> {
    let cascade = (store.note_window_count() % 6) as f32;
    let base = main_bounds.unwrap_or_else(|| {
        Bounds::centered(
            None,
            size(px(NOTE_WINDOW_WIDTH), px(NOTE_WINDOW_HEIGHT)),
            cx,
        )
    });
    let offset_x = if main_bounds.is_some() { 150. } else { 0. };
    let offset_y = if main_bounds.is_some() { 80. } else { 0. };
    point(
        base.origin.x + px(offset_x + cascade * 28.),
        base.origin.y + px(offset_y + cascade * 26.),
    )
}

/// 把保存过的位置与尺寸还原成窗口边界（并保证它仍在某块屏幕的可见范围内）。
fn restored_bounds(geometry: WindowGeometry, cx: &App) -> Bounds<Pixels> {
    let restored = Bounds {
        origin: point(px(geometry.x), px(geometry.y)),
        size: size(
            px(geometry.width.max(NOTE_WINDOW_MIN_WIDTH)),
            px(geometry.height.max(NOTE_WINDOW_MIN_HEIGHT)),
        ),
    };
    fit_to_displays(restored, cx)
}

/// 保证窗口至少有一部分落在某块屏幕的可见区域里：
/// - 与某块屏幕有交集时，把标题栏与左侧可抓取区域约束在屏幕内；
/// - 完全在屏幕外（例如拔掉了外接显示器）时，保留原来的尺寸并挪回主屏居中。
fn fit_to_displays(mut bounds: Bounds<Pixels>, cx: &App) -> Bounds<Pixels> {
    let displays = cx.displays();
    if displays.is_empty() {
        return bounds;
    }
    let areas: Vec<Bounds<Pixels>> = displays
        .iter()
        .map(|display| display.visible_bounds())
        .collect();
    if let Some(area) = areas.iter().find(|area| area.intersects(&bounds)) {
        let min_x = area.origin.x - bounds.size.width + px(120.);
        let max_x = area.origin.x + area.size.width - px(90.);
        let min_y = area.origin.y;
        let max_y = area.origin.y + area.size.height - px(48.);
        bounds.origin.x = if min_x <= max_x {
            bounds.origin.x.clamp(min_x, max_x)
        } else {
            area.origin.x
        };
        bounds.origin.y = if min_y <= max_y {
            bounds.origin.y.clamp(min_y, max_y)
        } else {
            area.origin.y
        };
        return bounds;
    }
    let primary = cx.primary_display().map(|display| display.visible_bounds());
    let area = primary.unwrap_or(areas[0]);
    let width = bounds.size.width.min(area.size.width);
    let height = bounds.size.height.min(area.size.height);
    Bounds::centered_at(area.center(), size(width, height))
}

/// 打开某张便签的独立窗口；如果它已经打开，则激活已有窗口。
pub fn open_note_window(
    store: Entity<NotesStore>,
    note_id: String,
    origin: Option<Point<Pixels>>,
    cx: &mut App,
) {
    let already_open = store.update(cx, |store, cx| store.focus_note_window(&note_id, cx));
    if already_open {
        return;
    }

    let saved_geometry = store.read(cx).note(&note_id).and_then(|note| note.window);
    let bounds = match saved_geometry {
        // 这张便签以前打开过（或挪动过窗口）：回到上次的位置和尺寸。
        Some(geometry) => restored_bounds(geometry, cx),
        None => {
            let origin = origin.unwrap_or_else(|| {
                let main_bounds = {
                    let handle = store.read(cx).main_window_handle();
                    handle
                        .and_then(|handle| handle.update(cx, |_, window, _| window.bounds()).ok())
                };
                next_note_origin(store.read(cx), main_bounds, cx)
            });
            // 新便签窗口的默认尺寸可在设置页「新建便签的默认值」里调整。
            let (default_w, default_h) = store.read(cx).settings().default_note_size.dimensions();
            let fresh = Bounds {
                origin,
                size: size(px(default_w), px(default_h)),
            };
            fit_to_displays(fresh, cx)
        }
    };
    let title = store
        .read(cx)
        .note(&note_id)
        .map(|note| note.display_title().to_string())
        .unwrap_or_else(|| UNTITLED.to_string());
    let options = note_window_options(bounds, title);
    let store_for_build = store.clone();
    let id_for_build = note_id.clone();
    let store_for_view = store;
    let id_for_view = note_id;

    gpui_kit::open_window(options, cx, move |window, cx| {
        let handle = window.window_handle();
        store_for_build.update(cx, |store, cx| {
            store.register_note_window(&id_for_build, handle, cx);
        });
        cx.new(|cx| NoteWindowView::new(store_for_view, id_for_view, window, cx))
    })
    .detach_and_log_err(cx);
}

impl Render for NoteWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let dark = store.is_dark();
        let note = store.note(&self.note_id).filter(|note| !note.trashed).cloned();
        let p = palette(dark);
        let font = ui_font_family();

        let body: AnyElement = match note {
            None => {
                self.render_unavailable(&p, paper(crate::model::NoteColor::Stone, dark), window, cx)
            }
            Some(note) => {
                let paper = paper(note.color, dark);
                if note.locked && !self.unlocked_here {
                    // 锁屏：只保留标题栏与 PIN 解锁界面，不渲染工具栏、正文与底部栏。
                    let header = self.render_header(
                        &p,
                        paper,
                        window.scale_factor(),
                        window.is_maximized(),
                        cx,
                    );
                    let lock_screen = self.render_lock_screen(&p, paper, cx);
                    v_flex()
                        .size_full()
                        .bg(paper.bg)
                        .text_color(paper.ink)
                        .border_1()
                        .border_color(paper.line.opacity(0.8))
                        .child(header)
                        .child(lock_screen)
                        .into_any_element()
                } else {
                let words = note.word_count();
                let images = richtext::image_count(&note.body);
                let stats = if images > 0 {
                    format!("{words} 字 · {images} 张图片")
                } else {
                    format!("{words} 字")
                };
                let status_color = if store.save_failed() { p.danger } else { p.success };
                let status_text = if store.save_failed() { "保存失败" } else { "已保存" };
                let edited = format_edited_at(note.updated_at, chrono::Local::now());

                let panels: AnyElement = match self.panel {
                    Panel::Link => self.render_link_panel(paper, cx),
                    Panel::None => div().into_any_element(),
                };

                let footer = h_flex()
                    .h(px(36.))
                    .w_full()
                    .flex_shrink_0()
                    .justify_between()
                    .items_center()
                    .px(px(14.))
                    .border_t_1()
                    .border_color(paper.line.opacity(0.7))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(paper.muted)
                                    .child(stats),
                            )
                            .child(dot(paper.muted.opacity(0.55), 3.))
                            .child(dot(status_color, 5.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(paper.muted)
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(paper.muted)
                            .child(format!("编辑于 {edited}")),
                    );

                v_flex()
                    .size_full()
                    .bg(paper.bg)
                    .text_color(paper.ink)
                    .border_1()
                    .border_color(paper.line.opacity(0.8))
                    .on_action(cx.listener(Self::on_format_bold))
                    .on_action(cx.listener(Self::on_format_italic))
                    .on_action(cx.listener(Self::on_format_underline))
                    .on_action(cx.listener(Self::on_format_strike))
                    .on_action(cx.listener(Self::on_format_todo))
                    .on_action(cx.listener(Self::on_format_bullet))
                    .on_action(cx.listener(Self::on_format_ordered))
                    .on_action(cx.listener(Self::on_format_quote))
                    .on_action(cx.listener(Self::on_open_link_panel))
                    .on_action(cx.listener(Self::on_toggle_text_color))
                    .on_action(cx.listener(Self::on_toggle_highlight))
                    .on_action(cx.listener(Self::on_insert_image))
                    .child(self.render_header(&p, paper, window.scale_factor(), window.is_maximized(), cx))
                    .child(self.render_toolbar(&p, paper, cx))
                    .child(panels)
                    .child(self.render_content(&p, paper, window, cx))
                    .child(footer)
                    .into_any_element()
                }
            }
        };

        let viewer = self
            .image_viewer
            .as_mut()
            .map(|viewer| viewer.render(window, cx));
        let mut root = v_flex()
            .relative()
            .size_full()
            .font_family(font)
            .bg(p.bg)
            .text_color(p.text)
            .child(body);
        if let Some(viewer) = viewer {
            root = root.child(viewer);
        }
        root
    }
}
