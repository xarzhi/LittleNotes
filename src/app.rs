//! 主窗口：侧边栏 + 便签列表 / 设置页。
//!
//! 主窗口不再内嵌编辑器：点击任意便签卡片会为它打开一个独立窗口，
//! 主窗口只负责浏览、筛选、分类管理与设置。

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    Selectable, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::InteractiveElement as _;
use gpui_kit::*;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::Local;

use crate::backup;
use crate::hotkeys::{Hotkey, HotkeyAction, HotkeyKey};
use crate::model::{
    CardDensity, CloseAction, Counts, Filter, Note, NoteColor, NoteSize, SortOrder, ThemePref,
    compute_counts, format_time, query_notes,
};
use crate::note_window::{next_note_origin, open_note_window};
use crate::richtext;
use crate::store::{NotesStore, UNCATEGORIZED};
use crate::theme::{
    MEDIUM, Palette, SEMIBOLD, category_color, default_ui_font_family, palette, paper,
    ui_font_family,
};
use crate::ui::{dot, icon, icon_button, logo_mark, note_illustration};
use crate::{FocusSearch, NewNote, ToggleTheme};

const SIDEBAR_WIDTH: f32 = 228.;

/// 设置页里优先展示的常见中文字体（只显示系统里实际安装了的）。
const CURATED_FONTS: [&str; 16] = [
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "SimSun",
    "SimHei",
    "KaiTi",
    "FangSong",
    "DengXian",
    "NSimSun",
    "Noto Sans SC",
    "Noto Serif SC",
    "Source Han Sans SC",
    "PingFang SC",
    "Hiragino Sans GB",
    "WenQuanYi Micro Hei",
    "Arial",
    "Georgia",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainPage {
    Notes,
    Settings,
}

/// 排序切换时的 FLIP 过渡状态：每张卡片初始应偏移的像素，随进度归零。
#[derive(Default)]
struct FlipState {
    /// 排序前位置减去排序后布局位置得到的位移：正值向下、负值向上；随时间归零。
    offsets: HashMap<String, Pixels>,
    /// 过渡进度 0..=1。
    progress: f32,
}

/// FLIP 过渡时长与每帧间隔。
const FLIP_DURATION_MS: f32 = 280.0;
const FLIP_FRAME_MS: u64 = 16;

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// 手动排序时拖拽卡片的状态：记录按下位置与各卡片高度，据此实时计算新的插入位置。
struct DragSortState {
    /// 正在拖动的便签 id。
    id: String,
    /// 按下时指针到卡片顶部的距离。
    grab_dy: Pixels,
    /// 当前指针的窗口 y 坐标。
    pointer_y: Pixels,
    /// 拖动开始时列表第一张卡片的顶部（窗口坐标）。
    list_top: Pixels,
    /// 每张可见卡片的高度。
    heights: HashMap<String, Pixels>,
    /// 卡片之间的间距。
    gap: Pixels,
    /// 当前展示顺序（可见便签 id）。
    order: Vec<String>,
    /// 被拖动卡片在当前顺序里的布局偏移（相对 list_top）。
    slot_offset: Pixels,
}

pub struct NotesApp {
    store: Entity<NotesStore>,
    search_input: Entity<InputState>,
    category_input: Entity<InputState>,
    filter: Filter,
    sort: SortOrder,
    /// 列表每次 prepaint 后记录的便签卡片边界（窗口坐标），用于排序时计算 FLIP 位移。
    card_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// 正在进行的排序 FLIP 过渡动画；为 `None` 或进度到达 1 时表示静止。
    flip: Option<Rc<RefCell<FlipState>>>,
    /// 手动排序模式下正在拖动的卡片。
    drag_sort: Option<Rc<RefCell<DragSortState>>>,
    page: MainPage,
    adding_category: bool,
    /// 鼠标当前悬停的分类行（索引）：数字与删除按钮据此渐隐渐显。
    hovered_category: Option<usize>,
    /// 设置页里正在等待用户按键录入的全局快捷键动作。
    hotkey_capture: Option<HotkeyAction>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// 下拉菜单里点击某一项时，把动作转发给主窗口视图并带上便签 id。
fn menu_action<F>(
    weak: WeakEntity<NotesApp>,
    note_id: String,
    action: F,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static
where
    F: Fn(&mut NotesApp, &str, &mut Window, &mut Context<NotesApp>) + 'static,
{
    move |_, window, cx| {
        let note_id = note_id.clone();
        let _ = weak.update(cx, |this, cx| action(this, &note_id, window, cx));
    }
}

impl NotesApp {
    pub fn new(store: Entity<NotesStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索标题、正文或分类…")
        });
        let category_input = cx.new(|cx| InputState::new(window, cx).placeholder("新分类名称"));

        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |_this: &mut Self, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );

        let category_sub = cx.subscribe_in(
            &category_input,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_new_category(window, cx);
                }
            },
        );

        let store_sub = cx.observe_in(&store, window, |this: &mut Self, _store, _window, cx| {
            this.reconcile_filter(cx);
            cx.notify();
        });

        // 窗口移动、缩放或最大化 / 还原后刷新标题栏按钮图标。
        let bounds_sub = cx.observe_window_bounds(window, |_this, _window, cx| cx.notify());

        // 窗口与启动行为：关闭主窗口时按设置「退出」或「最小化至托盘」。
        let store_for_close = store.clone();
        window.on_window_should_close(cx, move |window, cx| {
            match store_for_close.read(cx).settings().close_action {
                CloseAction::Exit => true,
                CloseAction::Minimize => {
                    crate::native::hide_window(window);
                    false
                }
            }
        });

        let app = Self {
            store,
            search_input,
            category_input,
            filter: Filter::All,
            sort: SortOrder::UpdatedDesc,
            card_bounds: Rc::new(RefCell::new(HashMap::new())),
            flip: None,
            drag_sort: None,
            page: MainPage::Notes,
            adding_category: false,
            hovered_category: None,
            hotkey_capture: None,
            focus_handle,
            _subscriptions: vec![search_sub, category_sub, store_sub, bounds_sub],
        };
        window.focus(&app.focus_handle, cx);
        app
    }

    // ---------- 数据与筛选 ----------

    fn visible_notes(&self, cx: &App) -> Vec<Note> {
        let query = self.search_input.read(cx).value().to_string();
        let store = self.store.read(cx);
        query_notes(store.notes(), &self.filter, &query, self.sort)
            .into_iter()
            .cloned()
            .collect()
    }

    /// 根据上一帧记录的卡片位置与高度，按新排序顺序推算每张卡片的新位置并得到 FLIP 位移。
    fn compute_flip_offsets(&self, cx: &App) -> Option<HashMap<String, Pixels>> {
        let ordered = self.visible_notes(cx);
        let bounds = self.card_bounds.borrow();
        if ordered.len() <= 1 || bounds.len() != ordered.len() {
            return None;
        }
        let mut base_y: Option<Pixels> = None;
        for note in &ordered {
            let b = bounds.get(&note.id)?;
            base_y = Some(match base_y {
                Some(y) => y.min(b.origin.y),
                None => b.origin.y,
            });
        }
        let gap = if self.store.read(cx).settings().card_density == CardDensity::Compact {
            px(4.)
        } else {
            px(8.)
        };
        let mut cursor = base_y?;
        let mut offsets = HashMap::with_capacity(ordered.len());
        let mut moved = false;
        for note in &ordered {
            let b = bounds.get(&note.id)?;
            let dy = b.origin.y - cursor;
            if dy != px(0.) {
                moved = true;
            }
            offsets.insert(note.id.clone(), dy);
            cursor += b.size.height + gap;
        }
        moved.then_some(offsets)
    }

    /// 修改排序方式：立即重排列表，并用 FLIP 位移让卡片从旧位置平滑滑到新位置。
    fn set_sort(&mut self, sort: SortOrder, cx: &mut Context<Self>) {
        if self.sort == sort {
            return;
        }
        self.sort = sort;
        self.drag_sort = None;
        let Some(offsets) = self.compute_flip_offsets(cx) else {
            self.flip = None;
            cx.notify();
            return;
        };
        let state = Rc::new(RefCell::new(FlipState {
            offsets,
            progress: 0.0,
        }));
        self.flip = Some(state.clone());
        cx.notify();

        let flip = state;
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(FLIP_FRAME_MS))
                    .await;
                let progress =
                    (started.elapsed().as_secs_f32() * 1000.0 / FLIP_DURATION_MS).min(1.0);
                flip.borrow_mut().progress = progress;
                let done = progress >= 1.0;
                let alive = this
                    .update(cx, |this, cx| {
                        let same = this
                            .flip
                            .as_ref()
                            .is_some_and(|current| Rc::ptr_eq(current, &flip));
                        if same && done {
                            this.flip = None;
                        }
                        cx.notify();
                        same
                    })
                    .unwrap_or(false);
                if !alive || done {
                    return;
                }
            }
        })
        .detach();
    }

    /// 手动排序：在卡片左侧的拖动手柄上按下时，记录所有卡片的初始位置与高度。
    fn start_drag_sort(
        &mut self,
        id: &str,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.sort != SortOrder::Manual {
            return;
        }
        let notes = self.visible_notes(cx);
        if notes.len() <= 1 {
            return;
        }
        let bounds = self.card_bounds.borrow();
        let mut heights = HashMap::with_capacity(notes.len());
        let mut order = Vec::with_capacity(notes.len());
        let mut list_top: Option<Pixels> = None;
        for note in &notes {
            let Some(bound) = bounds.get(&note.id) else {
                return;
            };
            list_top = Some(match list_top {
                Some(top) => top.min(bound.origin.y),
                None => bound.origin.y,
            });
            heights.insert(note.id.clone(), bound.size.height);
            order.push(note.id.clone());
        }
        let Some(dragged) = bounds.get(id) else {
            return;
        };
        let list_top = list_top.unwrap_or(px(0.));
        let grab_dy = event.position.y - dragged.origin.y;
        let compact = self.store.read(cx).settings().card_density == CardDensity::Compact;
        let gap = px(if compact { 4. } else { 8. });
        self.flip = None;
        self.drag_sort = Some(Rc::new(RefCell::new(DragSortState {
            id: id.to_string(),
            grab_dy,
            pointer_y: event.position.y,
            list_top,
            heights,
            gap,
            order,
            slot_offset: px(0.),
        })));
        cx.notify();
    }

    /// 指针移动时按「其余卡片先紧凑排列」的方式计算插入位置，并实时更新顺序。
    fn update_drag_sort(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(state) = self.drag_sort.as_ref().cloned() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish_drag_sort(cx);
            return;
        }
        let mut drag = state.borrow_mut();
        drag.pointer_y = event.position.y;
        let dragged_id = drag.id.clone();
        let dragged_height = drag.heights.get(&dragged_id).copied().unwrap_or(px(44.));
        let pointer_center = drag.pointer_y - drag.grab_dy + dragged_height * 0.5;
        let others: Vec<String> = drag
            .order
            .iter()
            .filter(|item| **item != dragged_id)
            .cloned()
            .collect();
        let mut cursor = px(0.);
        let mut insert_index = others.len();
        for (index, other) in others.iter().enumerate() {
            let height = drag.heights.get(other).copied().unwrap_or(px(44.));
            let center = drag.list_top + cursor + height * 0.5;
            if pointer_center < center {
                insert_index = index;
                break;
            }
            cursor += height + drag.gap;
        }
        let mut next_order = others;
        next_order.insert(insert_index, dragged_id.clone());
        let changed_order = next_order != drag.order;
        if changed_order {
            drag.order = next_order;
        }
        let mut slot = px(0.);
        for item in &drag.order {
            if item == &dragged_id {
                break;
            }
            slot += drag.heights.get(item).copied().unwrap_or(px(44.)) + drag.gap;
        }
        drag.slot_offset = slot;
        drop(drag);
        if changed_order {
            cx.notify();
        }
    }

    /// 松开鼠标：把手动排序结果写入存储。
    fn finish_drag_sort(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.drag_sort.take() else {
            return;
        };
        let order = state.borrow().order.clone();
        self.store.update(cx, |store, cx| {
            store.reorder_manual(&order, cx);
        });
        cx.notify();
    }

    /// 当前筛选的分类被删除后，自动回到「全部便签」。
    fn reconcile_filter(&mut self, cx: &App) {
        if let Filter::Category(name) = &self.filter {
            if !self.store.read(cx).categories().iter().any(|item| item == name) {
                self.filter = Filter::All;
            }
        }
    }

    fn set_filter(&mut self, filter: Filter, _window: &mut Window, cx: &mut Context<Self>) {
        self.page = MainPage::Notes;
        self.adding_category = false;
        self.hotkey_capture = None;
        self.drag_sort = None;
        self.filter = filter;
        cx.notify();
    }

    // ---------- 便签操作 ----------

    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let origin = {
            let store = self.store.read(cx);
            Some(next_note_origin(store, Some(window.bounds()), cx))
        };
        open_note_window(self.store.clone(), id.to_string(), origin, cx);
    }

    fn create_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let category = match &self.filter {
            Filter::Category(name) => Some(name.clone()),
            _ => None,
        };
        if !self.search_input.read(cx).value().is_empty() {
            self.search_input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        let id = self
            .store
            .update(cx, |store, cx| store.create_note(category, cx));
        self.page = MainPage::Notes;
        self.hotkey_capture = None;
        if !matches!(self.filter, Filter::All | Filter::Category(_)) {
            self.filter = Filter::All;
        }
        let origin = {
            let store = self.store.read(cx);
            Some(next_note_origin(store, Some(window.bounds()), cx))
        };
        open_note_window(self.store.clone(), id, origin, cx);
        cx.notify();
    }

    fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.toggle_pin(id, cx);
        });
    }

    // ---------- 便签锁 ----------

    /// 请求锁定某张便签：已设置 PIN 时直接锁定，否则先引导设置 PIN。
    fn request_lock_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (has_pin, already) = {
            let store = self.store.read(cx);
            (
                store.has_lock_pin(),
                store.note(id).map(|note| note.locked).unwrap_or(false),
            )
        };
        if already {
            return;
        }
        if has_pin {
            self.store.update(cx, |store, cx| {
                store.set_note_locked(id, true, cx);
            });
            window.push_notification(
                Notification::success("正文与图片已在列表中隐藏，打开这张便签时需要输入 PIN。")
                    .title("便签已锁定"),
                cx,
            );
            cx.notify();
        } else {
            self.open_set_lock_pin_dialog(Some(id.to_string()), window, cx);
        }
    }

    /// 请求取消锁定：先验证当前 PIN，通过后恢复这张便签的正常显示。
    fn request_unlock_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pin_input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("输入当前 PIN"));
        let focus_first = Cell::new(true);
        let store = self.store.clone();
        let target_id = id.to_string();
        window.open_alert_dialog(cx, move |alert, window, cx| {
            if focus_first.replace(false) {
                pin_input.focus_handle(cx).focus(window, cx);
            }
            let pin_content = pin_input.clone();
            let pin_ok = pin_input.clone();
            let store_ok = store.clone();
            let target_ok = target_id.clone();
            alert
                .title("取消锁定便签")
                .description("输入便签锁 PIN，验证通过后这张便签会恢复显示正文与图片。")
                .content(move |content, _, _| {
                    content.child(Input::new(&pin_content).small().w_full())
                })
                .confirm()
                .show_cancel(true)
                .ok_text("取消锁定")
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let pin = pin_ok.read(cx).value().to_string();
                    if !store_ok.read(cx).verify_lock_pin(&pin) {
                        window.push_notification(
                            Notification::error("PIN 不正确，请再试一次。").title("无法取消锁定"),
                            cx,
                        );
                        return false;
                    }
                    store_ok.update(cx, |store, cx| {
                        store.set_note_locked(&target_ok, false, cx);
                    });
                    window.push_notification(
                        Notification::success("已取消锁定，便签恢复正常显示。").title("便签锁"),
                        cx,
                    );
                    true
                })
        });
    }

    /// 设置便签锁 PIN 的对话框；`then_lock` 为 `Some` 时设置完成后立刻锁定指定便签。
    fn open_set_lock_pin_dialog(
        &mut self,
        then_lock: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pin_input =
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("4–12 位数字"));
        let confirm_input =
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("再次输入 PIN"));
        let focus_first = Cell::new(true);
        let store = self.store.clone();
        let lock_id = then_lock.clone();
        window.open_alert_dialog(cx, move |alert, window, cx| {
            if focus_first.replace(false) {
                pin_input.focus_handle(cx).focus(window, cx);
            }
            let pin_content = pin_input.clone();
            let confirm_content = confirm_input.clone();
            let pin_ok = pin_input.clone();
            let confirm_ok = confirm_input.clone();
            let store_ok = store.clone();
            let lock_ok = lock_id.clone();
            let is_locking = lock_ok.is_some();
            alert
                .title("设置便签锁 PIN")
                .description(if is_locking {
                    "锁定后的便签会隐藏正文与图片，打开时需要输入这条 PIN（4–12 位数字）。"
                } else {
                    "设置后即可锁定任意便签，打开锁定便签时需要输入同一条 PIN（4–12 位数字）。"
                })
                .content(move |content, _, _| {
                    content.child(
                        v_flex()
                            .gap(px(8.))
                            .child(Input::new(&pin_content).small().w_full())
                            .child(Input::new(&confirm_content).small().w_full()),
                    )
                })
                .confirm()
                .show_cancel(true)
                .ok_text(if is_locking { "设置并锁定" } else { "保存" })
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let pin = pin_ok.read(cx).value().to_string();
                    let confirm = confirm_ok.read(cx).value().to_string();
                    if !crate::lock::valid_pin(&pin) {
                        window.push_notification(
                            Notification::error("PIN 需为 4–12 位数字。").title("PIN 无效"),
                            cx,
                        );
                        return false;
                    }
                    if pin != confirm {
                        window.push_notification(
                            Notification::error("两次输入的 PIN 不一致，请重新输入。")
                                .title("PIN 不一致"),
                            cx,
                        );
                        return false;
                    }
                    store_ok.update(cx, |store, cx| {
                        let _ = store.set_lock_pin(&pin, cx);
                        if let Some(id) = &lock_ok {
                            store.set_note_locked(id, true, cx);
                        }
                    });
                    window.push_notification(
                        Notification::success("便签锁 PIN 已设置并保存在本机。").title("便签锁"),
                        cx,
                    );
                    true
                })
        });
    }

    /// 修改便签锁 PIN：先验证当前 PIN，再设置并确认新 PIN。
    fn open_change_lock_pin_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current_input =
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("当前 PIN"));
        let new_input =
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("新的 PIN（4–12 位数字）"));
        let confirm_input =
            cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("再次输入新 PIN"));
        let focus_first = Cell::new(true);
        let store = self.store.clone();
        window.open_alert_dialog(cx, move |alert, window, cx| {
            if focus_first.replace(false) {
                current_input.focus_handle(cx).focus(window, cx);
            }
            let current_content = current_input.clone();
            let new_content = new_input.clone();
            let confirm_content = confirm_input.clone();
            let current_ok = current_input.clone();
            let new_ok = new_input.clone();
            let confirm_ok = confirm_input.clone();
            let store_ok = store.clone();
            alert
                .title("修改便签锁 PIN")
                .description("已锁定的便签会继续使用新 PIN 保护。")
                .content(move |content, _, _| {
                    content.child(
                        v_flex()
                            .gap(px(8.))
                            .child(Input::new(&current_content).small().w_full())
                            .child(Input::new(&new_content).small().w_full())
                            .child(Input::new(&confirm_content).small().w_full()),
                    )
                })
                .confirm()
                .show_cancel(true)
                .ok_text("保存新 PIN")
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let current = current_ok.read(cx).value().to_string();
                    let new_pin = new_ok.read(cx).value().to_string();
                    let confirm = confirm_ok.read(cx).value().to_string();
                    if !store_ok.read(cx).verify_lock_pin(&current) {
                        window.push_notification(
                            Notification::error("当前 PIN 不正确。").title("无法修改 PIN"),
                            cx,
                        );
                        return false;
                    }
                    if !crate::lock::valid_pin(&new_pin) {
                        window.push_notification(
                            Notification::error("PIN 需为 4–12 位数字。").title("新 PIN 无效"),
                            cx,
                        );
                        return false;
                    }
                    if new_pin != confirm {
                        window.push_notification(
                            Notification::error("两次输入的新 PIN 不一致。").title("PIN 不一致"),
                            cx,
                        );
                        return false;
                    }
                    store_ok.update(cx, |store, cx| {
                        let _ = store.set_lock_pin(&new_pin, cx);
                    });
                    window.push_notification(
                        Notification::success("便签锁 PIN 已更新。").title("便签锁"),
                        cx,
                    );
                    true
                })
        });
    }

    /// 关闭便签锁：验证当前 PIN 后清除 PIN，并解除所有便签的锁定。
    fn open_clear_lock_pin_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pin_input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("输入当前 PIN"));
        let focus_first = Cell::new(true);
        let store = self.store.clone();
        window.open_alert_dialog(cx, move |alert, window, cx| {
            if focus_first.replace(false) {
                pin_input.focus_handle(cx).focus(window, cx);
            }
            let pin_content = pin_input.clone();
            let pin_ok = pin_input.clone();
            let store_ok = store.clone();
            alert
                .title("关闭便签锁？")
                .description("验证当前 PIN 后会删除 PIN，并解除所有便签的锁定状态；便签内容不会丢失，之后可以重新设置 PIN。")
                .content(move |content, _, _| {
                    content.child(Input::new(&pin_content).small().w_full())
                })
                .confirm()
                .ok_variant(ButtonVariant::Danger)
                .show_cancel(true)
                .ok_text("关闭便签锁")
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let pin = pin_ok.read(cx).value().to_string();
                    if !store_ok.read(cx).verify_lock_pin(&pin) {
                        window.push_notification(
                            Notification::error("PIN 不正确，便签锁未关闭。").title("验证失败"),
                            cx,
                        );
                        return false;
                    }
                    store_ok.update(cx, |store, cx| {
                        store.clear_lock_pin(cx);
                    });
                    window.push_notification(
                        Notification::success("便签锁已关闭，所有便签都已解除锁定。").title("便签锁"),
                        cx,
                    );
                    true
                })
        });
    }

    fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.toggle_favorite(id, cx);
        });
    }

    fn toggle_archive(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let archived = self
            .store
            .read(cx)
            .note(id)
            .map(|note| note.archived)
            .unwrap_or(false);
        if archived {
            let changed = self
                .store
                .update(cx, |store, cx| store.unarchive_note(id, cx));
            if changed {
                window.push_notification(
                    Notification::success("便签已回到全部便签。").title("已取消归档"),
                    cx,
                );
            }
        } else {
            let changed = self.store.update(cx, |store, cx| store.archive_note(id, cx));
            if changed {
                window.push_notification(
                    Notification::info("便签已收起，可在左侧「归档」里找到。").title("已归档"),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn trash_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let trashed = self.store.update(cx, |store, cx| store.trash_note(id, cx));
        if trashed {
            window.push_notification(
                Notification::info("已移到回收站，需要时可以在那里恢复。").title("已删除便签"),
                cx,
            );
            cx.notify();
        }
    }

    fn restore_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let restored = self.store.update(cx, |store, cx| store.restore_note(id, cx));
        if restored {
            window.push_notification(
                Notification::success("便签已从回收站恢复。").title("恢复成功"),
                cx,
            );
            cx.notify();
        }
    }

    fn confirm_delete_forever(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let store = store.clone();
            let id = id.clone();
            alert
                .title("彻底删除这张便签？")
                .description("删除后将无法恢复，便签里的内容会永久消失。")
                .confirm()
                .ok_text("彻底删除")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("先留着")
                .on_ok(move |_, window, cx| {
                    store.update(cx, |store, cx| {
                        store.delete_forever(&id, cx);
                    });
                    window.push_notification(Notification::success("便签已彻底删除。"), cx);
                    true
                })
        });
    }

    fn confirm_empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self
            .store
            .read(cx)
            .notes()
            .iter()
            .filter(|note| note.trashed)
            .count();
        if count == 0 {
            return;
        }
        let store = self.store.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let store = store.clone();
            alert
                .title("清空回收站？")
                .description(format!(
                    "回收站里的 {count} 张便签将被永久删除，此操作无法撤销。"
                ))
                .confirm()
                .ok_text("清空回收站")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let removed = store.update(cx, |store, cx| store.empty_trash(cx));
                    window.push_notification(
                        Notification::success(format!("已清空回收站，共删除 {removed} 张便签。")),
                        cx,
                    );
                    true
                })
        });
    }

    // ---------- 分类操作 ----------

    fn start_add_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding_category = true;
        self.category_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.category_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn cancel_add_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding_category = false;
        self.category_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    fn commit_new_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.category_input.read(cx).value().to_string();
        let result = self.store.update(cx, |store, cx| store.add_category(&raw, cx));
        match result {
            Ok(name) => {
                self.adding_category = false;
                self.category_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                window.push_notification(
                    Notification::success(format!("已新增分类「{name}」。")).title("分类已添加"),
                    cx,
                );
            }
            Err(message) => {
                window.push_notification(Notification::error(message).title("无法添加分类"), cx);
            }
        }
        cx.notify();
    }

    fn remove_category(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let removed = self
            .store
            .update(cx, |store, cx| store.remove_category(name, cx));
        if removed {
            self.hovered_category = None;
            if self.filter == Filter::Category(name.to_string()) {
                self.filter = Filter::All;
            }
            window.push_notification(
                Notification::info(format!(
                    "分类「{name}」已删除，其中的便签已移到「{UNCATEGORIZED}」，内容不会丢失。"
                ))
                .title("已删除分类"),
                cx,
            );
            cx.notify();
        }
    }

    // ---------- 设置 ----------

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.toggle_theme(cx));
    }

    fn select_theme(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.set_theme(pref, cx));
    }

    fn toggle_autostart(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let result = self
            .store
            .update(cx, |store, cx| store.set_autostart(enabled, cx));
        match result {
            Ok(()) => window.push_notification(
                Notification::success(if enabled {
                    "已开启开机自启，下次登录系统时会在系统托盘静默启动（不弹出主窗口）。"
                } else {
                    "已关闭开机自启。"
                })
                .title("开机自启"),
                cx,
            ),
            Err(message) => {
                window.push_notification(Notification::error(message).title("设置失败"), cx)
            }
        }
        cx.notify();
    }

    // ---------- 全局快捷键设置 ----------

    /// 点击「修改」进入按键录入状态；再次点击同一项则取消。
    fn begin_hotkey_capture(
        &mut self,
        action: HotkeyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hotkey_capture == Some(action) {
            self.hotkey_capture = None;
        } else {
            self.hotkey_capture = Some(action);
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// 设置页录入快捷键期间拦截按键：Esc 取消，其余组合先尝试注册再保存。
    fn on_capture_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != MainPage::Settings {
            return;
        }
        let Some(action) = self.hotkey_capture else {
            return;
        };
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        let keystroke = &event.keystroke;
        let key = keystroke.key.to_ascii_lowercase();
        if key == "escape" {
            self.hotkey_capture = None;
            cx.notify();
            return;
        }
        // 只按下了修饰键本身：继续等待主键。
        if matches!(
            key.as_str(),
            "control" | "ctrl" | "alt" | "shift" | "platform" | "cmd" | "win" | "super" | "function"
        ) {
            return;
        }
        let Some(hotkey_key) = HotkeyKey::parse(&keystroke.key) else {
            window.push_notification(
                Notification::warning("全局快捷键的主键支持字母 A–Z、数字 0–9 与功能键 F1–F12。")
                    .title("不支持的按键"),
                cx,
            );
            return;
        };
        let hotkey = Hotkey {
            ctrl: keystroke.modifiers.control,
            alt: keystroke.modifiers.alt,
            shift: keystroke.modifiers.shift,
            win: keystroke.modifiers.platform,
            key: hotkey_key,
        };
        if !hotkey.is_valid() {
            window.push_notification(
                Notification::warning("请至少按住 Ctrl、Alt 或 Win 中的一个修饰键，再按主键。")
                    .title("快捷键无效"),
                cx,
            );
            return;
        }
        match self
            .store
            .update(cx, |store, cx| store.set_hotkey(action, hotkey, cx))
        {
            Ok(()) => {
                self.hotkey_capture = None;
                window.push_notification(
                    Notification::success(format!(
                        "「{}」的快捷键已设为 {}。",
                        action.label(),
                        hotkey
                    ))
                    .title("快捷键已更新"),
                    cx,
                );
            }
            Err(message) => {
                window.push_notification(
                    Notification::error(message).title("无法使用该快捷键"),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn reset_hotkeys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hotkey_capture = None;
        match self.store.update(cx, |store, cx| store.reset_hotkeys(cx)) {
            Ok(()) => window.push_notification(
                Notification::success(
                    "全局快捷键已恢复为 Alt+S（打开主窗口）与 Alt+N（新建便签）。",
                )
                .title("已恢复默认"),
                cx,
            ),
            Err(message) => {
                window.push_notification(Notification::error(message).title("恢复默认失败"), cx)
            }
        }
        cx.notify();
    }

    // ---------- 窗口与启动 / 默认值 / 外观 / 编辑 / 数据 / 关于 ----------

    fn set_close_action(&mut self, action: CloseAction, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.set_close_action(action, cx));
    }

    fn toggle_restore_windows(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.store
            .update(cx, |store, cx| store.set_restore_note_windows(enabled, cx));
        window.push_notification(
            Notification::info(if enabled {
                "下次启动时会自动重新打开这次还开着的便签窗口。"
            } else {
                "启动时只打开主窗口，不再恢复便签窗口。"
            })
            .title("启动行为"),
            cx,
        );
        cx.notify();
    }

    fn set_default_color(&mut self, color: Option<NoteColor>, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.set_default_color(color, cx));
    }

    fn set_default_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.set_default_category(category, cx));
    }

    fn set_default_note_size(&mut self, size: NoteSize, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.set_default_note_size(size, cx));
    }

    fn set_card_density(&mut self, density: CardDensity, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.set_card_density(density, cx));
    }

    fn set_trash_retention(&mut self, days: u16, window: &mut Window, cx: &mut Context<Self>) {
        let purged = self
            .store
            .update(cx, |store, cx| store.set_trash_retention_days(days, cx));
        let message = if days == 0 {
            "已关闭回收站自动清理，回收站里的便签会一直保留。".to_string()
        } else if purged > 0 {
            format!("回收站里超过 {days} 天的便签会自动删除，本次已清理 {purged} 张。")
        } else {
            format!("回收站里超过 {days} 天的便签会被自动清理。")
        };
        window.push_notification(Notification::info(message).title("回收站自动清理"), cx);
        cx.notify();
    }

    fn open_data_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.store.read(cx).data_root().to_path_buf();
        if let Err(message) = backup::open_path(&dir) {
            window.push_notification(Notification::error(message).title("无法打开数据目录"), cx);
        }
    }

    fn backup_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.read(cx).backup_database() {
            Ok(path) => window.push_notification(
                Notification::success(format!("数据库已备份到：{}", path.display()))
                    .title("备份完成"),
                cx,
            ),
            Err(message) => {
                window.push_notification(Notification::error(message).title("备份失败"), cx)
            }
        }
    }

    fn export_markdown(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        run_blocking(
            cx,
            || rfd::FileDialog::new().set_title("选择导出位置").pick_folder(),
            |this, folder, cx| {
                let Some(folder) = folder else {
                    return;
                };
                match this.store.read(cx).export_markdown(&folder) {
                    Ok((count, path)) => {
                        let _ = backup::open_path(&path);
                        notify_main(
                            &this.store,
                            Notification::success(format!(
                                "已导出 {count} 张便签到 {}",
                                path.display()
                            ))
                            .title("导出完成"),
                            cx,
                        );
                    }
                    Err(message) => {
                        notify_main(
                            &this.store,
                            Notification::error(message).title("导出失败"),
                            cx,
                        );
                    }
                }
            },
        );
    }

    fn export_json_backup(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        run_blocking(
            cx,
            || {
                let default_name =
                    format!("小纸条备份-{}.json", Local::now().format("%Y%m%d-%H%M%S"));
                rfd::FileDialog::new()
                    .set_title("保存 JSON 备份")
                    .add_filter("JSON 备份", &["json"])
                    .set_file_name(&default_name)
                    .save_file()
            },
            |this, path, cx| {
                let Some(path) = path else {
                    return;
                };
                let notification = match this.store.read(cx).export_json_backup(&path) {
                    Ok(()) => Notification::success(format!(
                        "全部便签、分类与设置已保存到：{}",
                        path.display()
                    ))
                    .title("备份完成"),
                    Err(message) => Notification::error(message).title("备份失败"),
                };
                notify_main(&this.store, notification, cx);
            },
        );
    }

    fn import_json_backup(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        run_blocking(
            cx,
            || {
                rfd::FileDialog::new()
                    .set_title("选择小纸条 JSON 备份")
                    .add_filter("JSON 备份", &["json"])
                    .pick_file()
            },
            |this, path, cx| {
                let Some(path) = path else {
                    return;
                };
                let result = this
                    .store
                    .update(cx, |store, cx| store.import_backup(&path, cx));
                let notification = match result {
                    Ok((imported, skipped)) => {
                        let detail = if skipped > 0 {
                            format!(
                                "导入 {imported} 张便签；另有 {skipped} 张因 id 已存在被跳过，不会覆盖现有内容。"
                            )
                        } else {
                            format!("成功导入 {imported} 张便签，缺少的分类已一并补上。")
                        };
                        Notification::success(detail).title("导入完成")
                    }
                    Err(message) => Notification::error(message).title("导入失败"),
                };
                notify_main(&this.store, notification, cx);
                cx.notify();
            },
        );
    }

    fn confirm_reset_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let store = store.clone();
            alert
                .title("重置全部设置？")
                .description(
                    "主题、字体、启动行为、快捷键、新建便签默认值、卡片密度、图片高度与备份偏好都会恢复默认；便签与分类内容不受影响。",
                )
                .confirm()
                .ok_text("重置设置")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let result = store.update(cx, |store, cx| store.reset_settings(cx));
                    match result {
                        Ok(()) => window.push_notification(
                            Notification::success("全部设置已恢复默认。").title("已重置"),
                            cx,
                        ),
                        Err(message) => window.push_notification(
                            Notification::warning(format!(
                                "大部分设置已恢复默认，但快捷键未能恢复：{message}"
                            ))
                            .title("部分重置"),
                            cx,
                        ),
                    }
                    true
                })
        });
    }

    fn open_project_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = backup::open_path(std::path::Path::new(backup::APP_REPO_URL)) {
            window.push_notification(Notification::error(message).title("无法打开项目主页"), cx);
        }
    }

    fn quit_app(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        crate::tray::shutdown();
        cx.quit();
    }

    fn render_hotkey_row(
        &self,
        action: HotkeyAction,
        hotkey: Hotkey,
        capturing: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_id = match action {
            HotkeyAction::OpenMain => "hotkey-open-main",
            HotkeyAction::NewNote => "hotkey-new-note",
        };

        let mut keys = h_flex().gap(px(4.)).items_center().flex_shrink_0();
        if capturing {
            keys = keys.child(
                div()
                    .px(px(9.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .bg(p.accent_soft)
                    .text_size(px(11.5))
                    .font_weight(MEDIUM)
                    .text_color(p.accent)
                    .child("请按下新快捷键…"),
            );
        } else {
            let parts = hotkey.key_parts();
            let last = parts.len().saturating_sub(1);
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    keys = keys.child(div().text_size(px(11.)).text_color(p.faint).child("+"));
                }
                keys = keys.child(
                    div()
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(p.border)
                        .bg(p.bg)
                        .text_size(px(11.))
                        .font_weight(SEMIBOLD)
                        .text_color(if index == last { p.text } else { p.text_soft })
                        .child(part.clone()),
                );
            }
        }

        let description = match action {
            HotkeyAction::OpenMain => "在任何窗口按下，都能打开或唤醒主窗口。",
            HotkeyAction::NewNote => "在任何窗口按下，都会新建一张便签并打开它的窗口。",
        };

        h_flex()
            .id(SharedString::from(row_id))
            .w_full()
            .justify_between()
            .items_center()
            .gap(px(16.))
            .py(px(2.))
            .child(
                v_flex()
                    .gap(px(3.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(SEMIBOLD)
                            .text_color(p.text)
                            .child(action.label()),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child(description),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .flex_shrink_0()
                    .child(keys)
                    .child(
                        Button::new(SharedString::from(format!("edit-{row_id}")))
                            .outline()
                            .small()
                            .h(px(30.))
                            .label(if capturing { "取消" } else { "修改" })
                            .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                                this.begin_hotkey_capture(action, window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn upload_font(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        run_blocking(
            cx,
            || {
                rfd::FileDialog::new()
                    .set_title("选择字体文件")
                    .add_filter("字体文件", &["ttf", "otf", "ttc"])
                    .pick_file()
            },
            |this, path, cx| {
                let Some(path) = path else {
                    return;
                };
                let result = this
                    .store
                    .update(cx, |store, cx| store.import_font(path, cx));
                let notification = match result {
                    Ok(family) => {
                        Notification::success(format!("已上传并启用字体「{family}」。"))
                            .title("字体已更新")
                    }
                    Err(message) => Notification::error(message).title("无法上传字体"),
                };
                notify_main(&this.store, notification, cx);
                cx.notify();
            },
        );
    }

    // ---------- Action 处理 ----------

    fn on_new_note(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        self.create_note(window, cx);
    }

    fn on_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.page = MainPage::Notes;
        self.hotkey_capture = None;
        self.search_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn on_toggle_theme(&mut self, _: &ToggleTheme, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_theme(cx);
    }

    // ---------- 标题栏 ----------

    fn render_titlebar(
        &self,
        window: &Window,
        p: &Palette,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 标题栏左侧保留品牌标识与标语，右侧使用与便签窗口一致的最小化 / 最大化(还原) / 关闭按钮。
        let minimize = titlebar_button(cx, "main-window-minimize", IconName::Minus, "最小化", p)
            .on_click(|_, window, _| window.minimize_window());
        let maximized = window.is_maximized();
        let maximize = titlebar_button(
            cx,
            "main-window-maximize",
            if maximized {
                IconName::Minimize2
            } else {
                IconName::Maximize
            },
            if maximized { "还原窗口" } else { "最大化" },
            p,
        )
        .on_click(cx.listener(|_, _, window, cx| {
            crate::native::toggle_maximize(window);
            cx.notify();
        }));
        let close = titlebar_button(cx, "main-window-close", IconName::X, "关闭", p).on_click(
            cx.listener(|this, _, window, cx| {
                match this.store.read(cx).settings().close_action {
                    CloseAction::Exit => this.quit_app(window, cx),
                    CloseAction::Minimize => crate::native::hide_window(window),
                }
            }),
        );

        let brand = h_flex()
            .id("main-titlebar-brand")
            .h_full()
            .items_center()
            .gap(px(9.))
            .pl(px(12.))
            .pr(px(4.))
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_move();
            })
            .child(logo_mark(22., scale_factor))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text)
                    .child("小纸条"),
            )
            .child(
                div()
                    .w(px(1.))
                    .h(px(12.))
                    .bg(p.border_strong)
                    .mx(px(2.)),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child("把灵感，贴在桌面上"),
            );

        let drag_spacer = div()
            .id("main-titlebar-drag")
            .flex_1()
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_move();
            });

        h_flex()
            .h(px(40.))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .bg(p.titlebar)
            .border_b_1()
            .border_color(p.border)
            .text_color(p.text)
            .child(brand)
            .child(drag_spacer)
            .child(
                h_flex()
                    .pr(px(6.))
                    .gap(px(2.))
                    .items_center()
                    .child(minimize)
                    .child(maximize)
                    .child(close),
            )
    }

    // ---------- 侧边栏 ----------

    fn render_sidebar(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (counts, categories, category_counts, settings_selected) = {
            let store = self.store.read(cx);
            let notes = store.notes();
            let categories = store.categories().to_vec();
            let category_counts: Vec<usize> = categories
                .iter()
                .map(|name| Counts::category(notes, name))
                .collect();
            (
                compute_counts(notes),
                categories,
                category_counts,
                self.page == MainPage::Settings,
            )
        };

        let nav = v_flex()
            .gap(px(2.))
            .child(self.render_nav_item(
                "nav-all",
                IconName::NotebookPen,
                "全部便签",
                counts.all,
                Filter::All,
                p,
                cx,
            ))
            .child(self.render_nav_item(
                "nav-pinned",
                IconName::Pin,
                "置顶",
                counts.pinned,
                Filter::Pinned,
                p,
                cx,
            ))
            .child(self.render_nav_item(
                "nav-favorite",
                IconName::Star,
                "收藏",
                counts.favorite,
                Filter::Favorite,
                p,
                cx,
            ))
            .child(self.render_nav_item(
                "nav-archived",
                IconName::Archive,
                "归档",
                counts.archived,
                Filter::Archived,
                p,
                cx,
            ))
            .child(self.render_nav_item(
                "nav-trash",
                IconName::Trash,
                "回收站",
                counts.trash,
                Filter::Trash,
                p,
                cx,
            ));

        // 分类区：标题右侧的 + 用于新增，每个分类右侧的 × 用于删除（默认分类也可以删）。
        let category_header = h_flex()
            .justify_between()
            .items_center()
            .mt(px(16.))
            .mb(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(SEMIBOLD)
                    .text_color(p.faint)
                    .child("分类"),
            )
            .child(
                div()
                    .id("add-category-toggle")
                    .size(px(20.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(p.sidebar_hover))
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        if this.adding_category {
                            this.cancel_add_category(window, cx);
                        } else {
                            this.start_add_category(window, cx);
                        }
                    }))
                    .child(icon(
                        if self.adding_category {
                            IconName::X
                        } else {
                            IconName::Plus
                        },
                        13.,
                        p.muted,
                    )),
            );

        let mut categories_col = v_flex().gap(px(1.)).child(category_header);

        if self.adding_category {
            let confirm = icon_button(
                cx,
                "add-category-confirm",
                IconName::Check,
                "添加分类",
                false,
                p.accent,
                p.accent_soft,
                p.success,
            )
            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                this.commit_new_category(window, cx);
            }));
            let cancel = icon_button(
                cx,
                "add-category-cancel",
                IconName::X,
                "取消",
                false,
                p.accent,
                p.accent_soft,
                p.muted,
            )
            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                this.cancel_add_category(window, cx);
            }));
            categories_col = categories_col.child(
                h_flex()
                    .gap(px(2.))
                    .items_center()
                    .px(px(4.))
                    .pb(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.category_input).small()),
                    )
                    .child(confirm)
                    .child(cancel),
            );
        }

        for (index, name) in categories.iter().enumerate() {
            let filter = Filter::Category(name.clone());
            let selected = self.page == MainPage::Notes && self.filter == filter;
            let hovered = self.hovered_category == Some(index);
            let color = category_color(name, p.is_dark);
            let name_for_click = name.clone();
            let name_for_delete = name.clone();

            let select_area = h_flex()
                .id(SharedString::from(format!("nav-category-{index}")))
                .flex_1()
                .min_w_0()
                .h_full()
                .pl(px(10.))
                .pr(px(4.))
                .gap(px(6.))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                    this.set_filter(Filter::Category(name_for_click.clone()), window, cx);
                }))
                .child(
                    h_flex()
                        .gap(px(9.))
                        .min_w_0()
                        .flex_1()
                        .child(dot(color, 7.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(if selected { SEMIBOLD } else { MEDIUM })
                                .text_color(if selected { p.accent } else { p.text_soft })
                                .child(name.clone()),
                        ),
                );

            // 右侧固定宽度槽位：默认只显示数字；鼠标悬停该行时数字渐隐、× 渐显。
            let count_text = category_counts[index].to_string();
            let count_color = if selected {
                p.accent.opacity(0.85)
            } else {
                p.faint
            };
            let fade = || {
                Animation::new(Duration::from_millis(160))
                    .with_easing(|t: f32| 1. - (1. - t) * (1. - t))
            };
            let count_anim = div()
                .text_size(px(11.))
                .text_color(count_color)
                .child(count_text)
                .with_animation(
                    SharedString::from(format!("nav-category-count-{index}-{}", hovered as u8)),
                    fade(),
                    move |el, delta| el.opacity(if hovered { 1. - delta } else { delta }),
                );

            let delete = div()
                .id(("nav-category-del", index))
                .size(px(20.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |style| style.bg(p.danger_soft))
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                    this.remove_category(&name_for_delete, window, cx);
                }))
                .child(icon(IconName::X, 11., p.muted))
                .with_animation(
                    SharedString::from(format!("nav-category-del-{index}-{}", hovered as u8)),
                    fade(),
                    move |el, delta| el.opacity(if hovered { delta } else { 1. - delta }),
                );

            let count_slot = div()
                .relative()
                .w(px(24.))
                .h(px(22.))
                .mr(px(2.))
                .flex_shrink_0()
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(count_anim),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(delete),
                );

            let row = h_flex()
                .id(("nav-category-row", index))
                .w_full()
                .h(px(31.))
                .rounded(px(9.))
                .items_center()
                .bg(if selected {
                    p.accent_soft
                } else {
                    p.accent_soft.opacity(0.0)
                })
                .hover(move |style| {
                    style.bg(if selected {
                        p.accent_soft
                    } else {
                        p.sidebar_hover
                    })
                })
                .on_hover(cx.listener(move |this: &mut Self, is_hovered: &bool, _window, cx| {
                    if *is_hovered {
                        if this.hovered_category != Some(index) {
                            this.hovered_category = Some(index);
                            cx.notify();
                        }
                    } else if this.hovered_category == Some(index) {
                        this.hovered_category = None;
                        cx.notify();
                    }
                }))
                .child(select_area)
                .child(count_slot);

            categories_col = categories_col.child(row);
        }

        if categories.is_empty() && !self.adding_category {
            categories_col = categories_col.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .line_height(px(18.))
                    .text_color(p.faint)
                    .child("还没有分类，点击上方 + 添加一个。"),
            );
        }

        let footer = h_flex()
            .h(px(60.))
            .flex_shrink_0()
            .px(px(14.))
            .justify_start()
            .items_center()
            .border_t_1()
            .border_color(p.sidebar_border)
            .child({
                let gear_fg = if settings_selected { p.accent } else { p.muted };
                let gear_hover_bg = if settings_selected {
                    p.accent_soft
                } else {
                    p.sidebar_hover
                };
                let gear_variant = ButtonCustomVariant::new(cx)
                    .color(if settings_selected {
                        p.accent_soft
                    } else {
                        p.sidebar.opacity(0.0)
                    })
                    .foreground(gear_fg)
                    .hover_foreground(if settings_selected { p.accent } else { p.text })
                    .hover(gear_hover_bg)
                    .active(p.accent_soft);
                Button::new("open-settings")
                    .custom(gear_variant)
                    .size(px(40.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .tooltip("设置")
                    .icon(icon(IconName::Settings, 22., gear_fg))
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                        this.page = if this.page == MainPage::Settings {
                            MainPage::Notes
                        } else {
                            MainPage::Settings
                        };
                        this.adding_category = false;
                        this.hotkey_capture = None;
                        cx.notify();
                    }))
            });

        let body = v_flex()
            .id("sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(12.))
            .pt(px(14.))
            .pb(px(12.))
            .child(
                Button::new("new-note")
                    .primary()
                    .w_full()
                    .h(px(40.))
                    .rounded(px(11.))
                    .icon(IconName::Plus)
                    .label("新建便签")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.create_note(window, cx);
                    })),
            )
            .child(section_label("便签", p, 16.))
            .child(nav)
            .child(categories_col);

        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.sidebar_border)
            .child(body)
            .child(footer)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_nav_item(
        &self,
        id: &'static str,
        icon_name: IconName,
        label: &'static str,
        count: usize,
        filter: Filter,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.page == MainPage::Notes && self.filter == filter;
        let filter_for_click = filter.clone();
        div()
            .id(id)
            .w_full()
            .h(px(34.))
            .px(px(10.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .bg(if selected {
                p.accent_soft
            } else {
                p.accent_soft.opacity(0.0)
            })
            .hover(move |style| {
                style.bg(if selected {
                    p.accent_soft
                } else {
                    p.sidebar_hover
                })
            })
            .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                this.set_filter(filter_for_click.clone(), window, cx);
            }))
            .child(
                h_flex()
                    .gap(px(9.))
                    .child(icon(
                        icon_name,
                        16.,
                        if selected { p.accent } else { p.muted },
                    ))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(if selected { SEMIBOLD } else { MEDIUM })
                            .text_color(if selected { p.accent } else { p.text_soft })
                            .child(label),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(if selected {
                        p.accent.opacity(0.85)
                    } else {
                        p.faint
                    })
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    // ---------- 便签列表 ----------

    fn render_list(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut notes = self.visible_notes(cx);
        let query = self.search_input.read(cx).value().to_string();
        let count = notes.len();
        let title = self.filter.title();
        let subtitle = self.filter.subtitle();
        let is_trash = self.filter.is_trash();
        let compact = self.store.read(cx).settings().card_density == CardDensity::Compact;

        let right_control: AnyElement = if is_trash && count > 0 {
            Button::new("empty-trash")
                .ghost()
                .small()
                .compact()
                .icon(IconName::Trash)
                .label("清空")
                .text_color(p.danger)
                .tooltip("清空回收站")
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                    this.confirm_empty_trash(window, cx);
                }))
                .into_any_element()
        } else if is_trash {
            div().into_any_element()
        } else {
            self.render_sort_popover(p, cx)
        };

        let header = v_flex()
            .flex_shrink_0()
            .px(px(22.))
            .pt(px(18.))
            .pb(px(10.))
            .child(
                h_flex()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .h(px(20.))
                                    .px(px(7.))
                                    .rounded_full()
                                    .bg(p.surface)
                                    .border_1()
                                    .border_color(p.border)
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.muted)
                                            .child(count.to_string()),
                                    ),
                            ),
                    )
                    .child(right_control),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(p.muted)
                    .child(subtitle),
            )
            .child(
                div().mt(px(12.)).w_full().max_w(px(520.)).child(
                    Input::new(&self.search_input)
                        .small()
                        .w_full()
                        .cleanable(true)
                        .prefix(icon(IconName::Search, 14., p.muted)),
                ),
            );

        let body: AnyElement = if notes.is_empty() {
            self.card_bounds.borrow_mut().clear();
            self.render_list_empty(p, query.trim(), cx)
        } else {
            // 排序过渡中：每张卡片从旧位置按 FLIP 位移平滑滑向新位置（进度 1 时位移归零）。
            let (flip_offsets, flip_factor) = match self.flip.as_ref() {
                Some(state) => {
                    let state = state.borrow();
                    if state.progress < 1.0 {
                        (
                            state.offsets.clone(),
                            1.0 - ease_out_cubic(state.progress),
                        )
                    } else {
                        (HashMap::new(), 0.0)
                    }
                }
                None => (HashMap::new(), 0.0),
            };

            // 手动拖拽进行中：按当前实时顺序渲染卡片，并算出被拖动卡片跟随指针的位移。
            let drag_view: Option<(String, Pixels)> = match self.drag_sort.as_ref() {
                Some(state) => {
                    let state = state.borrow();
                    if state.order.len() == notes.len() {
                        let mut map: HashMap<String, Note> = notes
                            .iter()
                            .map(|note| (note.id.clone(), note.clone()))
                            .collect();
                        let reordered: Vec<Note> = state
                            .order
                            .iter()
                            .filter_map(|id| map.remove(id))
                            .collect();
                        if reordered.len() == state.order.len() {
                            notes = reordered;
                        }
                    }
                    let dy = state.pointer_y
                        - state.grab_dy
                        - (state.list_top + state.slot_offset);
                    Some((state.id.clone(), dy))
                }
                None => None,
            };

            let list_ids: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
            let bounds_for_layout = self.card_bounds.clone();
            let flip_for_layout = self.flip.clone();
            let ids_for_layout = list_ids.clone();
            let mut list = v_flex()
                .on_children_prepainted(move |bounds, _window, _cx| {
                    // 动画进行中卡片带有相对位移，等落定后再记录纯布局位置。
                    if let Some(flip) = flip_for_layout.as_ref() {
                        if flip.borrow().progress < 1.0 {
                            return;
                        }
                    }
                    let mut measured = HashMap::with_capacity(ids_for_layout.len());
                    for (id, bounds) in ids_for_layout.iter().zip(bounds.iter()) {
                        measured.insert(id.clone(), *bounds);
                    }
                    *bounds_for_layout.borrow_mut() = measured;
                })
                .on_mouse_move(cx.listener(|this: &mut Self, event: &MouseMoveEvent, _window, cx| {
                    this.update_drag_sort(event, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this: &mut Self, _event: &MouseUpEvent, _window, cx| {
                        if this.drag_sort.is_some() {
                            this.finish_drag_sort(cx);
                        }
                    }),
                )
                .id("notes-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(14.))
                .pt(px(2.))
                .pb(px(18.))
                .gap(px(if compact { 4. } else { 8. }));
            for note in &notes {
                let open = self.store.read(cx).is_note_window_open(&note.id, cx);
                let dy = flip_offsets.get(&note.id).copied().unwrap_or(px(0.)) * flip_factor;
                let is_dragged = drag_view
                    .as_ref()
                    .is_some_and(|(id, _)| id == &note.id);
                let mut wrapper = div()
                    .relative()
                    .child(self.render_card(note, open, p, cx));
                if is_dragged {
                    let (_, drag_dy) = drag_view.as_ref().unwrap();
                    wrapper = wrapper.top(*drag_dy).shadow_lg();
                } else if dy != px(0.) {
                    wrapper = wrapper.top(dy);
                }
                list = list.child(wrapper);
            }
            list.into_any_element()
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.list_bg)
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// 右上角排序按钮：点击弹出与分类选择同款的浮层，列出全部排序方式，选中后立即重排并播放 FLIP 动画。
    fn render_sort_popover(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let current = self.sort;
        let palette = *p;
        let app = cx.entity().downgrade();
        Popover::new("note-sort-popover")
            .anchor(Anchor::TopRight)
            .offset(px(6.))
            .trigger(SortTrigger {
                label: current.label().into(),
                palette,
                open: false,
            })
            .content(move |_state, _window, cx| {
                let popover = cx.entity().downgrade();
                let mut list = v_flex().w(px(156.)).p(px(4.)).gap(px(2.));
                for (index, order) in SortOrder::ALL.into_iter().enumerate() {
                    let selected = order == current;
                    let app_for_click = app.clone();
                    let popover_for_click = popover.clone();
                    list = list.child(
                        h_flex()
                            .id(("note-sort-option", index))
                            .h(px(30.))
                            .w_full()
                            .px(px(8.))
                            .gap(px(8.))
                            .rounded(px(7.))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                palette.accent_soft
                            } else {
                                palette.surface.opacity(0.)
                            })
                            .hover(move |style| {
                                style.bg(if selected {
                                    palette.accent_soft
                                } else {
                                    palette.surface_hover
                                })
                            })
                            .on_click(move |_, window, cx| {
                                let _ = app_for_click.update(cx, |this: &mut NotesApp, cx| {
                                    this.set_sort(order, cx);
                                });
                                let _ = popover_for_click
                                    .update(cx, |state, cx| state.dismiss(window, cx));
                            })
                            .child(icon(
                                sort_icon(order),
                                14.,
                                if selected { palette.accent } else { palette.muted },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.5))
                                    .font_weight(if selected { SEMIBOLD } else { MEDIUM })
                                    .text_color(if selected {
                                        palette.text
                                    } else {
                                        palette.text_soft
                                    })
                                    .child(order.label()),
                            )
                            .child(if selected {
                                icon(IconName::Check, 13., palette.accent).into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    );
                }
                list.into_any_element()
            })
            .into_any_element()
    }

    fn render_list_empty(&self, p: &Palette, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let (title, description, show_new) = if !query.is_empty() {
            (
                "没有找到匹配的便签".to_string(),
                "换个更短的关键词试试，或者清空搜索框。".to_string(),
                false,
            )
        } else {
            match &self.filter {
                Filter::Trash => (
                    "回收站是空的".to_string(),
                    "删除的便签会暂存在这里，需要时还能恢复。".to_string(),
                    false,
                ),
                Filter::Archived => (
                    "还没有归档的便签".to_string(),
                    "在便签卡片右侧点击归档按钮，把暂时不用的内容收起来。".to_string(),
                    false,
                ),
                Filter::Pinned => (
                    "还没有置顶的便签".to_string(),
                    "点击便签卡片右侧的图钉，把重要的便签固定在最前面。".to_string(),
                    false,
                ),
                Filter::Favorite => (
                    "还没有收藏的便签".to_string(),
                    "点击便签卡片右侧的星标，收藏值得反复看的便签。".to_string(),
                    false,
                ),
                Filter::Category(name) => (
                    format!("「{name}」里还没有便签"),
                    "点击「新建便签」，新便签会自动归入这个分类。".to_string(),
                    true,
                ),
                Filter::All => (
                    "还没有便签".to_string(),
                    "点击「新建便签」，或者随时按 Alt + N 记下第一条想法。".to_string(),
                    true,
                ),
            }
        };

        let mut col = v_flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .py(px(40.))
            .px(px(18.))
            .child(note_illustration(p, p.is_dark))
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(320.))
                    .text_center()
                    .text_size(px(12.5))
                    .line_height(px(20.))
                    .text_color(p.muted)
                    .child(description),
            );

        if show_new {
            col = col.child(
                Button::new("list-empty-new")
                    .primary()
                    .mt(px(6.))
                    .icon(IconName::Plus)
                    .label("新建便签")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.create_note(window, cx);
                    })),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .child(col)
            .into_any_element()
    }

    fn render_card(
        &self,
        note: &Note,
        open: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = p.is_dark;
        let compact = self.store.read(cx).settings().card_density == CardDensity::Compact;
        let paper = paper(note.color, dark);
        let title = note.display_title().to_string();
        let locked = note.locked && !note.trashed;
        let snippet = if locked {
            String::new()
        } else {
            note.snippet(120)
        };
        let has_body = !snippet.is_empty();
        let images = if locked {
            0
        } else {
            richtext::image_count(&note.body)
        };
        let now = Local::now();
        let time_source = if note.trashed {
            note.trashed_at.unwrap_or(note.updated_at)
        } else {
            note.updated_at
        };
        let time = format_time(time_source, now);
        let category = if note.category.trim().is_empty() {
            UNCATEGORIZED.to_string()
        } else {
            note.category.clone()
        };
        let cat_color = category_color(&category, dark);
        let show_pin = note.pinned && !note.trashed;
        let show_star = note.favorite && !note.trashed;
        let show_archived = note.archived && !note.trashed;
        let is_trash = note.trashed;
        let content_id = note.id.clone();

        let flags = h_flex()
            .gap(px(4.))
            .flex_shrink_0()
            .mt(px(2.))
            .when(show_pin, |el| el.child(icon(IconName::Pin, 12., paper.accent)))
            .when(show_star, |el| el.child(icon(IconName::Star, 12., paper.accent)));

        let meta_left = h_flex()
            .gap(px(6.))
            .items_center()
            .child(
                h_flex()
                    .h(px(20.))
                    .px(px(7.))
                    .rounded(px(5.))
                    .bg(paper.line.opacity(0.55))
                    .gap(px(4.))
                    .items_center()
                    .child(dot(cat_color, 5.))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(MEDIUM)
                            .text_color(paper.ink.opacity(0.78))
                            .child(category),
                    ),
            )
            .when(locked, |el| {
                el.child(
                    h_flex()
                        .h(px(20.))
                        .px(px(7.))
                        .rounded(px(5.))
                        .bg(paper.accent.opacity(if dark { 0.22 } else { 0.14 }))
                        .gap(px(4.))
                        .items_center()
                        .child(icon(IconName::Lock, 11., paper.accent))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(MEDIUM)
                                .text_color(paper.accent)
                                .child("已锁定"),
                        ),
                )
            })
            .when(images > 0, |el| {
                el.child(
                    h_flex()
                        .h(px(20.))
                        .px(px(7.))
                        .rounded(px(5.))
                        .bg(paper.line.opacity(0.55))
                        .gap(px(4.))
                        .items_center()
                        .child(icon(IconName::Image, 11., paper.ink.opacity(0.72)))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(MEDIUM)
                                .text_color(paper.ink.opacity(0.78))
                                .child(format!("{images} 张图片")),
                        ),
                )
            })
            .when(show_archived, |el| {
                el.child(
                    div()
                        .h(px(20.))
                        .px(px(7.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(paper.line)
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(paper.muted)
                                .child("已归档"),
                        ),
                )
            })
            .when(open && !is_trash, |el| {
                el.child(
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .child(icon(IconName::AppWindow, 11., paper.accent))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(paper.accent)
                                .child("已打开"),
                        ),
                )
            });

        let content = v_flex()
            .id(SharedString::from(format!("note-card-{}", note.id)))
            .flex_1()
            .min_w_0()
            .px(px(14.))
            .py(px(if compact { 8. } else { 12. }))
            .rounded(px(12.))
            .when(!is_trash, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(paper.line.opacity(0.42)))
                    .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                        this.open_note(&content_id, window, cx);
                    }))
            })
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.))
                    .pr(px(28.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(15.))
                            .line_height(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_trash {
                                paper.ink.opacity(0.78)
                            } else {
                                paper.ink
                            })
                            .truncate()
                            .child(title),
                    )
                    .child(flags),
            )
            .child(if locked {
                h_flex()
                    .mt(px(if compact { 2. } else { 4. }))
                    .gap(px(5.))
                    .items_center()
                    .child(icon(IconName::Lock, 12., paper.muted.opacity(0.85)))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(19.))
                            .text_color(paper.muted)
                            .child("内容已锁定 · 输入 PIN 解锁后查看"),
                    )
            } else if has_body {
                div()
                    .mt(px(if compact { 2. } else { 4. }))
                    .text_size(px(12.5))
                    .line_height(px(19.))
                    .text_color(paper.muted)
                    .line_clamp(if compact { 1 } else { 2 })
                    .child(snippet)
            } else {
                div()
                    .mt(px(if compact { 2. } else { 4. }))
                    .text_size(px(12.5))
                    .line_height(px(19.))
                    .text_color(paper.muted.opacity(0.78))
                    .child(if is_trash {
                        if images > 0 {
                            format!("共 {images} 张图片")
                        } else {
                            "（没有内容）".to_string()
                        }
                    } else if images > 0 {
                        format!("共 {images} 张图片")
                    } else {
                        "还没有内容，点开写点什么".to_string()
                    })
            })
            .child(
                h_flex()
                    .mt(px(if compact { 6. } else { 9. }))
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(meta_left)
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(paper.muted.opacity(0.92))
                            .child(time),
                    ),
            );

        // 卡片右侧的「更多」按钮：点击展开下拉菜单，收纳这张便签的全部操作。
        // 它与可点击内容区是兄弟节点，因此点按钮不会触发打开便签。
        let view = cx.entity().downgrade();
        let card_id = note.id.clone();
        let is_pinned = note.pinned;
        let is_favorite = note.favorite;
        let is_archived = note.archived;
        let is_locked = note.locked;
        let more_button = Button::new(SharedString::from(format!("card-more-{}", note.id)))
            .small()
            .compact()
            .ghost()
            .icon(icon(IconName::Ellipsis, 16., paper.ink.opacity(0.66)))
            .tooltip("更多操作")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _window, _cx| {
                if is_trash {
                    menu.item(
                        PopupMenuItem::new("恢复便签")
                            .icon(IconName::RotateCcw)
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, window, cx| {
                                this.restore_note(id, window, cx);
                            })),
                    )
                    .item(
                        PopupMenuItem::new("彻底删除")
                            .icon(IconName::Trash)
                            .danger()
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, window, cx| {
                                this.confirm_delete_forever(id.to_string(), window, cx);
                            })),
                    )
                } else {
                    menu.item(
                        PopupMenuItem::new("打开便签")
                            .icon(IconName::AppWindow)
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, window, cx| {
                                this.open_note(id, window, cx);
                            })),
                    )
                    .item(
                        PopupMenuItem::new(if is_locked { "取消锁定" } else { "锁定便签" })
                            .icon(if is_locked { IconName::LockOpen } else { IconName::Lock })
                            .on_click(menu_action(view.clone(), card_id.clone(), move |this, id, window, cx| {
                                if is_locked {
                                    this.request_unlock_note(id, window, cx);
                                } else {
                                    this.request_lock_note(id, window, cx);
                                }
                            })),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(if is_pinned { "取消置顶" } else { "置顶便签" })
                            .icon(IconName::Pin)
                            .checked(is_pinned)
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, _window, cx| {
                                this.toggle_pin(id, cx);
                            })),
                    )
                    .item(
                        PopupMenuItem::new(if is_favorite { "取消收藏" } else { "收藏便签" })
                            .icon(IconName::Star)
                            .checked(is_favorite)
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, _window, cx| {
                                this.toggle_favorite(id, cx);
                            })),
                    )
                    .item(
                        PopupMenuItem::new(if is_archived { "取消归档" } else { "归档便签" })
                            .icon(if is_archived {
                                IconName::ArchiveRestore
                            } else {
                                IconName::Archive
                            })
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, window, cx| {
                                this.toggle_archive(id, window, cx);
                            })),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("移到回收站")
                            .icon(IconName::Trash)
                            .danger()
                            .on_click(menu_action(view.clone(), card_id.clone(), |this, id, window, cx| {
                                this.trash_note(id, window, cx);
                            })),
                    )
                }
            });

        let actions: AnyElement = div()
            .absolute()
            .top(px(9.))
            .right(px(9.))
            .child(more_button)
            .into_any_element();

        // 手动排序模式下，每张卡片左侧出现拖动手柄。
        let grip: Option<AnyElement> = if self.sort == SortOrder::Manual && !is_trash {
            let drag_id = note.id.clone();
            Some(
                div()
                    .id(SharedString::from(format!("note-card-grip-{}", note.id)))
                    .w(px(22.))
                    .h(px(38.))
                    .ml(px(4.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_grab()
                    .hover(move |style| style.bg(paper.line.opacity(0.5)))
                    .child(icon(IconName::GripVertical, 14., paper.muted.opacity(0.8)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this: &mut Self, event: &MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.start_drag_sort(&drag_id, event, cx);
                        }),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        h_flex()
            .id(SharedString::from(format!("note-card-row-{}", note.id)))
            .relative()
            .w_full()
            .rounded(px(8.))
            .bg(paper.bg)
            .border_1()
            .border_color(if open && !is_trash {
                p.accent.opacity(0.6)
            } else {
                paper.line.opacity(0.85)
            })
            .shadow_sm()
            .items_center()
            .hover(move |style| {
                style.border_color(if open && !is_trash {
                    p.accent.opacity(0.6)
                } else {
                    paper.accent.opacity(0.7)
                })
            })
            .when_some(grip, |el, grip| el.child(grip))
            .child(content)
            .child(actions)
            .into_any_element()
    }

    // ---------- 设置页 ----------

    fn render_settings(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (settings, uploaded, theme_pref, open_main_hotkey, new_note_hotkey, categories) = {
            let store = self.store.read(cx);
            let (open_main_hotkey, new_note_hotkey) = store.hotkeys();
            (
                store.settings().clone(),
                store.uploaded_fonts().to_vec(),
                store.theme_pref(),
                open_main_hotkey,
                new_note_hotkey,
                store.categories().to_vec(),
            )
        };
        let data_root_label = self.store.read(cx).data_root().display().to_string();
        let font_family = settings.font_family.clone();
        let autostart = settings.autostart;
        let all_fonts = cx.text_system().all_font_names();

        let installed: Vec<&'static str> = {
            let mut seen: Vec<&'static str> = Vec::new();
            for name in CURATED_FONTS {
                let exists = all_fonts.iter().any(|item| item.eq_ignore_ascii_case(name));
                if exists && !seen.iter().any(|item| item.eq_ignore_ascii_case(name)) {
                    seen.push(name);
                }
            }
            seen
        };

        let header = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(10.))
            .px(px(22.))
            .pt(px(18.))
            .pb(px(12.))
            .child(
                icon_button(
                    cx,
                    "settings-back",
                    IconName::ArrowLeft,
                    "返回便签列表",
                    false,
                    p.accent,
                    p.accent_soft,
                    p.muted,
                )
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.page = MainPage::Notes;
                    this.hotkey_capture = None;
                    cx.notify();
                })),
            )
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text)
                            .child("设置"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.muted)
                            .child("启动与窗口、默认值、外观、编辑、快捷键、数据备份与关于，所有窗口即时同步"),
                    ),
            );

        // ---- 通用设置：开机自启 / 关闭主窗口行为 / 启动时恢复便签窗口 ----
        let autostart_switch = Switch::new("autostart-switch")
            .checked(autostart)
            .on_change(cx.listener(|this: &mut Self, checked: &bool, window, cx| {
                this.toggle_autostart(*checked, window, cx);
            }));
        let restore_switch = Switch::new("restore-windows-switch")
            .checked(settings.restore_note_windows)
            .on_change(cx.listener(|this: &mut Self, checked: &bool, window, cx| {
                this.toggle_restore_windows(*checked, window, cx);
            }));

        let close_row = h_flex()
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                option_button(
                    "close-exit",
                    CloseAction::Exit.label(),
                    settings.close_action == CloseAction::Exit,
                    p,
                    cx,
                )
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_close_action(CloseAction::Exit, cx);
                })),
            )
            .child(
                option_button(
                    "close-minimize",
                    CloseAction::Minimize.label(),
                    settings.close_action == CloseAction::Minimize,
                    p,
                    cx,
                )
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_close_action(CloseAction::Minimize, cx);
                })),
            );

        let general_card = settings_card(p)
            .child(setting_row(
                "开机自启",
                "登录系统后静默启动到系统托盘（不弹出主窗口），随时按全局快捷键或点击托盘图标记下想法。",
                autostart_switch,
                p,
            ))
            .child(settings_divider(p))
            .child(setting_row(
                "关闭主窗口时",
                "选「最小化至托盘」后主窗口会隐藏到系统托盘，程序继续在后台运行；左键单击托盘图标或按「打开主窗口」的全局快捷键可随时唤回，右键托盘图标可选择「打开主页面」「新建便签」「退出程序」；需要彻底退出时也可在本页底部点「退出程序」。",
                close_row,
                p,
            ))
            .child(settings_divider(p))
            .child(setting_row(
                "启动时恢复便签窗口",
                "下次启动时自动重新打开这次退出前还开着的便签窗口（回收站里的便签除外）。",
                restore_switch,
                p,
            ));

        // ---- 新建便签的默认值：纸色 / 分类 / 窗口尺寸 ----
        let mut color_row = h_flex()
            .flex_wrap()
            .gap(px(6.))
            .items_center()
            .child(
                option_button(
                    "default-color-random",
                    "随机",
                    settings.default_color.is_none(),
                    p,
                    cx,
                )
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_default_color(None, cx);
                })),
            );
        for (index, color) in NoteColor::ALL.into_iter().enumerate() {
            let selected = settings.default_color == Some(color);
            color_row = color_row.child(
                option_button(
                    SharedString::from(format!("default-color-{index}")),
                    color.label(),
                    selected,
                    p,
                    cx,
                )
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_default_color(Some(color), cx);
                })),
            );
        }

        let mut category_row = h_flex()
            .flex_wrap()
            .gap(px(6.))
            .items_center()
            .child(
                option_button(
                    "default-category-follow",
                    "跟随当前视图",
                    settings.default_category.is_none(),
                    p,
                    cx,
                )
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_default_category(None, cx);
                })),
            );
        for (index, name) in categories.iter().enumerate() {
            let selected = settings.default_category.as_deref() == Some(name.as_str());
            let target = Some(name.clone());
            category_row = category_row.child(
                option_button(
                    SharedString::from(format!("default-category-{index}")),
                    name.clone(),
                    selected,
                    p,
                    cx,
                )
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_default_category(target.clone(), cx);
                })),
            );
        }

        let mut size_row = h_flex().gap(px(6.)).flex_shrink_0();
        for size in NoteSize::ALL {
            let (w, h) = size.dimensions();
            size_row = size_row.child(
                option_button(
                    SharedString::from(format!("default-size-{}", size.label())),
                    format!("{} · {}×{}", size.label(), w as u32, h as u32),
                    settings.default_note_size == size,
                    p,
                    cx,
                )
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _window, cx| {
                    this.set_default_note_size(size, cx);
                })),
            );
        }

        let color_desc = if settings.default_color.is_some() {
            "新建便签固定使用选中的纸张颜色；选「随机」则每次从八种纸色里随机挑一种。"
        } else {
            "默认「随机」：每次新建便签都从八种纸张颜色里随机挑一种。"
        };
        let category_desc = match &settings.default_category {
            Some(name) => format!(
                "新建便签默认归入「{name}」；在左侧选中某个分类后新建时，仍优先进入当前分类。"
            ),
            None => "默认「跟随当前视图」：在某个分类里新建就归入该分类，否则归入「随记」。".to_string(),
        };

        let defaults_card = settings_card(p)
            .child(
                v_flex()
                    .gap(px(8.))
                    .w_full()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(SEMIBOLD)
                            .text_color(p.text)
                            .child("默认纸色"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child(color_desc),
                    )
                    .child(color_row),
            )
            .child(settings_divider(p))
            .child(
                v_flex()
                    .gap(px(8.))
                    .w_full()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(SEMIBOLD)
                            .text_color(p.text)
                            .child("默认分类"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child(category_desc),
                    )
                    .child(category_row),
            )
            .child(settings_divider(p))
            .child(setting_row(
                "新便签窗口大小",
                "新建便签独立窗口的默认宽高（之后仍可自由拖动缩放，并会记住每张便签的窗口位置）。",
                size_row,
                p,
            ));

        // ---- 外观设置：主题 / 卡片密度 / 字体 ----
        let theme_row = setting_row(
            "主题切换",
            "浅色、深色，或跟随 Windows 系统的深浅色模式自动切换；所有便签窗口与组件样式会一起生效。",
            h_flex()
                .gap(px(6.))
                .flex_shrink_0()
                .child(
                    option_icon_button(
                        "theme-light",
                        "浅色",
                        IconName::Sun,
                        theme_pref == ThemePref::Light,
                        p,
                        cx,
                    )
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                        this.select_theme(ThemePref::Light, cx);
                    })),
                )
                .child(
                    option_icon_button(
                        "theme-dark",
                        "深色",
                        IconName::Moon,
                        theme_pref == ThemePref::Dark,
                        p,
                        cx,
                    )
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                        this.select_theme(ThemePref::Dark, cx);
                    })),
                )
                .child(
                    option_icon_button(
                        "theme-system",
                        "跟随系统",
                        IconName::Monitor,
                        theme_pref == ThemePref::System,
                        p,
                        cx,
                    )
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                        this.select_theme(ThemePref::System, cx);
                    })),
                ),
            p,
        );

        let density_row = setting_row(
            "卡片密度",
            "「舒适」信息更舒展；「紧凑」缩小卡片内边距与摘要行数，一屏能看更多便签。",
            h_flex()
                .gap(px(6.))
                .flex_shrink_0()
                .child(
                    option_button(
                        "density-comfortable",
                        CardDensity::Comfortable.label(),
                        settings.card_density == CardDensity::Comfortable,
                        p,
                        cx,
                    )
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                        this.set_card_density(CardDensity::Comfortable, cx);
                    })),
                )
                .child(
                    option_button(
                        "density-compact",
                        CardDensity::Compact.label(),
                        settings.card_density == CardDensity::Compact,
                        p,
                        cx,
                    )
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _window, cx| {
                        this.set_card_density(CardDensity::Compact, cx);
                    })),
                ),
            p,
        );

        let current_font_label = match &font_family {
            Some(name) => name.clone(),
            None => format!("{}（默认）", default_ui_font_family()),
        };

        // 字体下拉框的候选项：默认字体、已安装的常见字体、已上传的字体（按族名去重）。
        let mut font_options: Vec<(String, Option<String>)> = Vec::new();
        font_options.push((format!("默认字体（{}）", default_ui_font_family()), None));
        let mut seen_fonts: Vec<String> = vec![default_ui_font_family().to_ascii_lowercase()];
        for name in &installed {
            let key = name.to_ascii_lowercase();
            if !seen_fonts.contains(&key) {
                seen_fonts.push(key);
                font_options.push(((*name).to_string(), Some((*name).to_string())));
            }
        }
        for font in &uploaded {
            let key = font.family.to_ascii_lowercase();
            if !seen_fonts.contains(&key) {
                seen_fonts.push(key);
                font_options.push((
                    format!("{}（已上传）", font.family),
                    Some(font.family.clone()),
                ));
            }
        }
        let store_for_font = self.store.clone();
        let font_palette = *p;
        let current_font_value = font_family.clone();
        let font_popover = Popover::new("font-select-popover")
            .anchor(Anchor::TopRight)
            .offset(px(6.))
            .trigger(FontSelectTrigger {
                label: current_font_label.clone().into(),
                p: *p,
                open: false,
            })
            .content(move |_state, _window, cx| {
                let popover = cx.entity().downgrade();
                let mut list = v_flex()
                    .id("font-option-list")
                    .w(px(220.))
                    .p(px(4.))
                    .gap(px(2.))
                    .max_h(px(300.))
                    .overflow_y_scroll();
                for (index, (label, value)) in font_options.iter().enumerate() {
                    let selected = match (&current_font_value, value) {
                        (None, None) => true,
                        (Some(current), Some(candidate)) => {
                            current.eq_ignore_ascii_case(candidate)
                        }
                        _ => false,
                    };
                    let store = store_for_font.clone();
                    let picked = value.clone();
                    let popover_for_click = popover.clone();
                    list = list.child(
                        h_flex()
                            .id(("font-option", index))
                            .h(px(30.))
                            .w_full()
                            .px(px(8.))
                            .gap(px(7.))
                            .rounded(px(7.))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                font_palette.accent_soft
                            } else {
                                font_palette.surface.opacity(0.)
                            })
                            .hover(move |style| {
                                style.bg(if selected {
                                    font_palette.accent_soft
                                } else {
                                    font_palette.surface_hover
                                })
                            })
                            .on_click(move |_, window, cx| {
                                store.update(cx, |store, cx| {
                                    store.set_font_family(picked.clone(), cx);
                                });
                                let _ = popover_for_click
                                    .update(cx, |state, cx| state.dismiss(window, cx));
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .font_weight(if selected { SEMIBOLD } else { MEDIUM })
                                    .text_color(if selected {
                                        font_palette.accent
                                    } else {
                                        font_palette.text_soft
                                    })
                                    .child(label.clone()),
                            )
                            .child(if selected {
                                icon(IconName::Check, 13., font_palette.accent).into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    );
                }
                list.into_any_element()
            });

        let font_controls = h_flex()
            .gap(px(8.))
            .items_center()
            .flex_shrink_0()
            .child(
                Button::new("upload-font")
                    .outline()
                    .small()
                    .h(px(32.))
                    .icon(IconName::Upload)
                    .label("上传字体文件")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.upload_font(window, cx);
                    })),
            )
            .child(font_popover);
        let font_row = setting_row(
            "字体切换",
            format!(
                "当前使用：{current_font_label}。可上传 .ttf / .otf / .ttc 字体文件，或从右侧下拉框切换默认、已安装与已上传的字体。"
            ),
            font_controls,
            p,
        );

        let appearance_card = settings_card(p)
            .child(theme_row)
            .child(settings_divider(p))
            .child(density_row)
            .child(settings_divider(p))
            .child(font_row);

        // ---- 编辑细节 ----
        let editing_card = settings_card(p)
            .child(setting_row(
                "正文排版与图片",
                "正文统一使用 14.5px 字号与 25px 行距，标题、待办、引用、高亮与图片都在同一页内所见即所得；图片独占一行、水平居中，宽度随正文宽度自适应，最大显示到图片原始尺寸；双击图片可打开大图查看器。格式快捷键可在便签窗口的工具栏提示里查看。",
                div()
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child("所见即所得 · 自动保存"),
                p,
            ));

        // ---- 快捷键设置 ----
        let capturing = self.hotkey_capture;
        let hotkeys_are_default = (open_main_hotkey, new_note_hotkey)
            == (
                HotkeyAction::OpenMain.default_hotkey(),
                HotkeyAction::NewNote.default_hotkey(),
            );
        let hotkey_card = settings_card(p)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        v_flex()
                            .gap(px(3.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(SEMIBOLD)
                                    .text_color(p.text)
                                    .child("全局快捷键"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(18.))
                                    .text_color(p.muted)
                                    .child("点击「修改」后按下新组合键（Esc 取消）；需同时按住 Ctrl、Alt 或 Win，主键支持 A–Z、0–9 与 F1–F12。"),
                            ),
                    )
                    .when(!hotkeys_are_default, |row| {
                        row.child(
                            Button::new("reset-hotkeys")
                                .outline()
                                .small()
                                .h(px(30.))
                                .label("恢复默认")
                                .on_click(cx.listener(
                                    |this: &mut Self, _: &ClickEvent, window, cx| {
                                        this.reset_hotkeys(window, cx);
                                    },
                                )),
                        )
                    }),
            )
            .child(self.render_hotkey_row(
                HotkeyAction::OpenMain,
                open_main_hotkey,
                capturing == Some(HotkeyAction::OpenMain),
                p,
                cx,
            ))
            .child(settings_divider(p))
            .child(self.render_hotkey_row(
                HotkeyAction::NewNote,
                new_note_hotkey,
                capturing == Some(HotkeyAction::NewNote),
                p,
                cx,
            ));

        // ---- 便签锁 ----
        let lock_enabled = settings.lock_pin_hash.is_some();
        let lock_actions = if lock_enabled {
            h_flex()
                .gap(px(8.))
                .flex_shrink_0()
                .child(
                    Button::new("change-lock-pin")
                        .outline()
                        .small()
                        .h(px(30.))
                        .icon(IconName::Lock)
                        .label("修改 PIN")
                        .on_click(cx.listener(
                            |this: &mut Self, _: &ClickEvent, window, cx| {
                                this.open_change_lock_pin_dialog(window, cx);
                            },
                        )),
                )
                .child(
                    Button::new("clear-lock-pin")
                        .outline()
                        .small()
                        .h(px(30.))
                        .icon(IconName::LockOpen)
                        .label("关闭便签锁")
                        .on_click(cx.listener(
                            |this: &mut Self, _: &ClickEvent, window, cx| {
                                this.open_clear_lock_pin_dialog(window, cx);
                            },
                        )),
                )
                .into_any_element()
        } else {
            Button::new("set-lock-pin")
                .outline()
                .small()
                .h(px(30.))
                .icon(IconName::Lock)
                .label("设置便签锁 PIN")
                .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                    this.open_set_lock_pin_dialog(None, window, cx);
                }))
                .into_any_element()
        };
        let lock_card = settings_card(p)
            .child(
                v_flex()
                    .gap(px(3.))
                    .w_full()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(SEMIBOLD)
                            .text_color(p.text)
                            .child("单张便签加锁"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child("锁定后的便签会隐藏正文与图片，打开时需要先输入 PIN 解锁；在主窗口便签卡片的「⋯」菜单里可以逐张上锁或取消锁定，卡片上也会显示锁形标记。PIN 只保存在本机数据库里（加盐哈希）。"),
                    ),
            )
            .child(settings_divider(p))
            .child(setting_row(
                if lock_enabled {
                    "便签锁已开启"
                } else {
                    "便签锁未开启"
                },
                if lock_enabled {
                    "可以修改 PIN；关闭便签锁会同时解锁全部已锁定的便签，之后可重新设置。"
                } else {
                    "设置一条 4–12 位数字的 PIN 后，就可以给任意便签加锁。"
                },
                lock_actions,
                p,
            ));

        // ---- 数据与备份 ----
        let open_dir_button = Button::new("open-data-dir")
            .outline()
            .small()
            .h(px(30.))
            .icon(IconName::FolderOpen)
            .label("打开目录")
            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                this.open_data_dir(window, cx);
            }));

        let action_buttons = h_flex()
            .flex_wrap()
            .gap(px(8.))
            .w_full()
            .child(
                Button::new("backup-db")
                    .outline()
                    .small()
                    .h(px(32.))
                    .icon(IconName::Database)
                    .label("备份数据库")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.backup_database(window, cx);
                    })),
            )
            .child(
                Button::new("export-markdown")
                    .outline()
                    .small()
                    .h(px(32.))
                    .icon(IconName::FileDown)
                    .label("导出 Markdown")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.export_markdown(window, cx);
                    })),
            )
            .child(
                Button::new("export-json")
                    .outline()
                    .small()
                    .h(px(32.))
                    .icon(IconName::Download)
                    .label("导出 JSON 备份")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.export_json_backup(window, cx);
                    })),
            )
            .child(
                Button::new("import-json")
                    .outline()
                    .small()
                    .h(px(32.))
                    .icon(IconName::Upload)
                    .label("导入 JSON 备份")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.import_json_backup(window, cx);
                    })),
            );

        let mut retention_row = h_flex().gap(px(6.)).flex_shrink_0();
        for (days, label) in [(0u16, "关闭"), (7, "7 天"), (30, "30 天")] {
            retention_row = retention_row.child(
                option_button(
                    SharedString::from(format!("trash-retention-{days}")),
                    label,
                    settings.trash_retention_days == days,
                    p,
                    cx,
                )
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
                    this.set_trash_retention(days, window, cx);
                })),
            );
        }

        let data_card = settings_card(p)
            .child(setting_row(
                "数据目录",
                "数据库、图片、字体与备份都保存在这里；可用环境变量 QINGJIAN_DATA_DIR 指定到其他位置。",
                open_dir_button,
                p,
            ))
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(p.bg)
                    .border_1()
                    .border_color(p.border)
                    .text_size(px(11.5))
                    .font_family(crate::theme::mono_font_family())
                    .text_color(p.text_soft)
                    .child(data_root_label),
            )
            .child(settings_divider(p))
            .child(
                v_flex()
                    .gap(px(8.))
                    .w_full()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(SEMIBOLD)
                            .text_color(p.text)
                            .child("备份与迁移"),
                    )
                    .child(action_buttons)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(18.))
                            .text_color(p.muted)
                            .child("「备份数据库」会在数据目录的 backups/ 下生成一份带时间戳的完整数据库快照；「导出 Markdown」把全部未删除的便签写成一个文件夹并自动打开；「JSON 备份」包含便签、分类与设置，导入时只补上不存在的便签与新分类，不会覆盖现有内容。"),
                    ),
            )
            .child(settings_divider(p))
            .child(setting_row(
                "回收站自动清理",
                "开启后，回收站里超过保留天数的便签会在启动或切换此项时自动彻底删除；默认关闭。",
                retention_row,
                p,
            ));

        // ---- 关于与维护 ----
        let about_card = settings_card(p)
            .child(
                h_flex()
                    .gap(px(12.))
                    .items_center()
                    .child(logo_mark(46., 2.))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .child("小纸条"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.muted)
                                    .child(format!(
                                        "版本 v{} · 把灵感，贴在桌面上",
                                        env!("CARGO_PKG_VERSION")
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(18.))
                                    .text_color(p.muted)
                                    .child("一款使用 GPUI Kit（Rust）构建的本地桌面便签应用，所有便签都保存在本机，不上传云端。"),
                            ),
                    ),
            )
            .child(settings_divider(p))
            .child(setting_row(
                "项目主页",
                backup::APP_REPO_URL,
                Button::new("open-repo")
                    .outline()
                    .small()
                    .h(px(30.))
                    .icon(IconName::Github)
                    .label("打开项目主页")
                    .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                        this.open_project_page(window, cx);
                    })),
                p,
            ))
            .child(setting_row(
                "维护",
                "「重置全部设置」只影响设置项，不会删除任何便签与分类；「退出程序」会关闭主窗口与所有便签窗口。",
                h_flex()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(
                        Button::new("reset-settings")
                            .outline()
                            .small()
                            .h(px(30.))
                            .icon(IconName::RotateCcw)
                            .label("重置全部设置")
                            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                                this.confirm_reset_settings(window, cx);
                            })),
                    )
                    .child(
                        Button::new("quit-app")
                            .danger()
                            .small()
                            .h(px(30.))
                            .icon(IconName::PowerOff)
                            .label("退出程序")
                            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
                                this.quit_app(window, cx);
                            })),
                    ),
                p,
            ));

        let scroll = div()
            .id("settings-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(680.))
                    .px(px(22.))
                    .pb(px(26.))
                    .gap(px(10.))
                    .child(section_label("通用设置 · 窗口与启动行为", p, 2.))
                    .child(general_card)
                    .child(section_label("新建便签的默认值", p, 10.))
                    .child(defaults_card)
                    .child(section_label("外观设置", p, 10.))
                    .child(appearance_card)
                    .child(section_label("编辑细节", p, 10.))
                    .child(editing_card)
                    .child(section_label("快捷键设置", p, 10.))
                    .child(hotkey_card)
                    .child(section_label("便签锁", p, 10.))
                    .child(lock_card)
                    .child(section_label("数据与备份", p, 10.))
                    .child(data_card)
                    .child(section_label("关于与维护", p, 10.))
                    .child(about_card),
            );

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.list_bg)
            .child(header)
            .child(scroll)
            .into_any_element()
    }
}

/// 排序下拉框的触发按钮：显示当前排序方式，外观与原排序按钮一致，右侧带下拉箭头。
#[derive(IntoElement)]
struct SortTrigger {
    label: SharedString,
    palette: Palette,
    open: bool,
}

impl Selectable for SortTrigger {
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

impl RenderOnce for SortTrigger {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = self.palette;
        h_flex()
            .id("note-sort-trigger")
            .h(px(26.))
            .px(px(8.))
            .gap(px(5.))
            .rounded(px(7.))
            .items_center()
            .cursor_pointer()
            .bg(if self.open {
                p.accent_soft
            } else {
                p.surface.opacity(0.)
            })
            .hover(move |style| {
                style.bg(if self.open {
                    p.accent_soft
                } else {
                    p.surface_hover
                })
            })
            .child(icon(
                IconName::ArrowUpDown,
                14.,
                if self.open { p.accent } else { p.muted },
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(MEDIUM)
                    .text_color(if self.open { p.accent } else { p.muted })
                    .child(self.label),
            )
            .child(icon(
                IconName::ChevronDown,
                11.,
                if self.open { p.accent } else { p.faint },
            ))
    }
}

fn sort_icon(order: SortOrder) -> IconName {
    match order {
        SortOrder::UpdatedDesc => IconName::Clock,
        SortOrder::CreatedDesc => IconName::CalendarPlus,
        SortOrder::TitleAsc => IconName::ArrowDownAZ,
        SortOrder::Manual => IconName::ListOrdered,
    }
}

/// 设置页字体下拉框的触发按钮：显示当前字体，右侧带下拉箭头。
#[derive(IntoElement)]
struct FontSelectTrigger {
    label: SharedString,
    p: Palette,
    open: bool,
}

impl Selectable for FontSelectTrigger {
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

impl RenderOnce for FontSelectTrigger {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let p = self.p;
        h_flex()
            .id("font-select-trigger")
            .flex_shrink_0()
            .h(px(32.))
            .w(px(188.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(if self.open {
                p.accent.opacity(0.7)
            } else {
                p.border_strong
            })
            .bg(if self.open {
                p.accent_soft.opacity(0.6)
            } else {
                p.surface
            })
            .items_center()
            .justify_between()
            .cursor_pointer()
            .hover(move |style| {
                style
                    .bg(p.surface_hover)
                    .border_color(p.accent.opacity(0.6))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .font_weight(MEDIUM)
                    .text_color(p.text)
                    .child(self.label),
            )
            .child(icon(
                IconName::ChevronDown,
                14.,
                if self.open { p.accent } else { p.muted },
            ))
    }
}

fn section_label(label: &'static str, p: &Palette, top: f32) -> AnyElement {
    div()
        .px(px(4.))
        .mt(px(top))
        .mb(px(2.))
        .text_size(px(11.5))
        .font_weight(SEMIBOLD)
        .text_color(p.faint)
        .child(label)
        .into_any_element()
}

/// 在后台线程执行会阻塞的本地操作（系统文件对话框、导出等），完成后再回到主线程处理结果。
///
/// 系统文件对话框会开启自己的嵌套消息循环；如果直接在 GPUI 的输入事件分发里同步调用，
/// 期间触发的定时器任务可能在 App 仍被借用时重入导致 panic，所以统一放到后台线程。
fn run_blocking<R, F, C>(cx: &mut Context<NotesApp>, task: F, done: C)
where
    R: Send + 'static,
    F: FnOnce() -> R + Send + 'static,
    C: FnOnce(&mut NotesApp, R, &mut Context<NotesApp>) + 'static,
{
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(task());
    });
    cx.spawn(async move |this, cx| {
        let Ok(result) = rx.await else {
            return;
        };
        let _ = this.update(cx, |this, cx| done(this, result, cx));
    })
    .detach();
}

/// 从后台任务回到主线程后，用主窗口弹出通知。
fn notify_main(store: &Entity<NotesStore>, notification: Notification, cx: &mut Context<NotesApp>) {
    if let Some(handle) = store.read(cx).main_window_handle() {
        let _ = handle.update(cx, |_, window, cx| {
            window.push_notification(notification, cx);
        });
    }
}

/// 设置项卡片容器：圆角白底 + 内边距 + 统一间距。
fn settings_card(p: &Palette) -> Div {
    v_flex()
        .w_full()
        .rounded(px(14.))
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .p(px(16.))
        .gap(px(14.))
}

fn settings_divider(p: &Palette) -> AnyElement {
    div().h(px(1.)).w_full().bg(p.border).into_any_element()
}

/// 一行设置：左侧标题与说明，右侧控件。
fn setting_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    p: &Palette,
) -> AnyElement {
    h_flex()
        .w_full()
        .justify_between()
        .items_center()
        .gap(px(16.))
        .child(
            v_flex()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(SEMIBOLD)
                        .text_color(p.text)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(18.))
                        .text_color(p.muted)
                        .child(description.into()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .child(control.into_any_element()),
        )
        .into_any_element()
}

/// 设置页里的选项按钮：选中时填充强调色，否则描边。
fn option_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
    p: &Palette,
    _cx: &App,
) -> Button {
    let button = Button::new(id.into())
        .small()
        .h(px(30.))
        .label(label.into());
    if selected {
        button.primary()
    } else {
        button.outline().text_color(p.text_soft)
    }
}

/// 带图标的选项按钮（主题切换等）。
fn option_icon_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon_name: IconName,
    selected: bool,
    p: &Palette,
    _cx: &App,
) -> Button {
    let fg = if selected { p.on_accent } else { p.text_soft };
    let button = Button::new(id.into())
        .small()
        .h(px(30.))
        .icon(icon(icon_name, 14., fg))
        .label(label.into());
    if selected {
        button.primary()
    } else {
        button.outline().text_color(p.text_soft)
    }
}

/// 主窗口标题栏右侧的窗口按钮（最小化 / 最大化·还原 / 关闭）：与便签窗口顶栏按钮同样式的圆角小图标按钮。
fn titlebar_button(
    cx: &App,
    id: &'static str,
    icon_name: IconName,
    tooltip: &'static str,
    p: &Palette,
) -> Button {
    let idle_fg = p.text.opacity(0.72);
    let hover_bg = p.text.opacity(if p.is_dark { 0.22 } else { 0.12 });
    let press_bg = p.accent.opacity(if p.is_dark { 0.38 } else { 0.26 });
    let variant = ButtonCustomVariant::new(cx)
        .color(p.text.opacity(0.0))
        .foreground(idle_fg)
        .hover_foreground(p.text)
        .hover(hover_bg)
        .active(press_bg);
    Button::new(id)
        .custom(variant)
        .size(px(24.))
        .rounded(px(6.))
        .cursor_pointer()
        .tooltip(SharedString::from(tooltip))
        .icon(icon(icon_name, 15., idle_fg))
}

impl Render for NotesApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.store.read(cx).is_dark();
        let p = palette(dark);
        let scale_factor = window.scale_factor();
        let content: AnyElement = match self.page {
            MainPage::Notes => self.render_list(&p, cx),
            MainPage::Settings => self.render_settings(&p, cx),
        };

        v_flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .font_family(ui_font_family())
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_capture_key_down))
            .on_action(cx.listener(Self::on_new_note))
            .on_action(cx.listener(Self::on_focus_search))
            .on_action(cx.listener(Self::on_toggle_theme))
            .child(self.render_titlebar(window, &p, scale_factor, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(&p, cx))
                    .child(content),
            )
    }
}

/// 打开（或重新创建）主窗口。全局快捷键 Alt + S 在主窗口被关闭后也会调用它。
pub fn open_main_window(store: Entity<NotesStore>, cx: &mut App) {
    let window_bounds = Bounds::centered(None, size(px(900.), px(680.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(window_bounds)),
        window_min_size: Some(size(px(740.), px(540.))),
        titlebar: Some(TitlebarOptions {
            title: Some("小纸条".into()),
            ..TitleBar::title_bar_options()
        }),
        app_owns_titlebar_drag: true,
        app_id: Some("com.xiaozhitiao.notes".to_string()),
        ..Default::default()
    };

    let store_for_view = store.clone();
    let store_for_window = store;
    gpui_kit::open_window(options, cx, move |window, cx| {
        let handle = window.window_handle();
        store_for_window.update(cx, |store, cx| store.set_main_window(handle, cx));
        cx.new(|cx| NotesApp::new(store_for_view, window, cx))
    })
    .detach_and_log_err(cx);
}
