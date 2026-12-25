//! 图片查看器：在便签窗口内双击图片后打开的模态弹层，铺满整个便签窗口，
//! 提供类似前端 Viewer 库的大图浏览体验——深色遮罩、顶部工具栏缩放、
//! 滚轮缩放、拖拽平移、双击切换缩放、90° 旋转、Esc 或点击图片外空白关闭。

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::StyledImage as _;
use gpui_kit::*;

use crate::images;
use crate::note_window::NoteWindowView;
use crate::theme::{SEMIBOLD, c, ui_font_family};
use crate::ui::icon;

const TOOLBAR_H: f32 = 46.;
/// 缩放上限（相对于图片原始像素的倍数）。
const MAX_SCALE: f32 = 8.;
/// 工具栏与图片区之间的视觉留白。
const STAGE_PADDING: f32 = 24.;

const VIEWER_BG: u32 = 0x141210;
const VIEWER_BAR: u32 = 0x1F1C19;
const VIEWER_LINE: u32 = 0x36302A;
const VIEWER_TEXT: u32 = 0xF2EBE0;
const VIEWER_MUTED: u32 = 0xA9A095;
const VIEWER_HOVER: u32 = 0x3A342E;
const VIEWER_ICON: u32 = 0xC9C0B4;

/// 弹层内一次鼠标按下的处理结果：是否需要关闭整个查看弹层。
pub enum ViewerDown {
    Close,
    Changed,
    None,
}

/// 便签窗口内的图片查看弹层状态，由 [`NoteWindowView`] 持有。
pub struct ViewerState {
    path: PathBuf,
    title: SharedString,
    /// 图片的原始像素尺寸（旋转前）。
    natural: (f32, f32),
    /// 顺时针旋转的 90° 步数：0..=3。
    rotation: u8,
    /// `true` 时按窗口大小自适应显示；`false` 时使用 `zoom`。
    fit: bool,
    /// 相对于原始像素的显示比例（`1.0` = 100%）。
    zoom: f32,
    /// 相对图片区中心的平移量（像素）。
    pan: Point<f32>,
    /// 拖拽起点与起始平移量。
    drag: Option<(Point<Pixels>, Point<f32>)>,
    /// 旋转后的缓存图像（避免每帧重复解码）。
    rotated_cache: Option<(u8, Arc<RenderImage>)>,
    /// 弹层的焦点句柄：打开时聚焦它，键盘（Esc / 缩放）才由弹层响应。
    focus_handle: FocusHandle,
}

impl ViewerState {
    pub fn new(
        path: PathBuf,
        title: String,
        dims: Option<(u32, u32)>,
        focus_handle: FocusHandle,
    ) -> Self {
        let natural = dims
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| (w as f32, h as f32))
            .or_else(|| {
                std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| images::image_size(&bytes))
                    .map(|(w, h)| (w as f32, h as f32))
            })
            .filter(|(w, h)| *w > 0. && *h > 0.)
            .unwrap_or((960., 640.));
        Self {
            path,
            title: title.into(),
            natural,
            rotation: 0,
            fit: true,
            zoom: 1.,
            pan: point(0., 0.),
            drag: None,
            rotated_cache: None,
            focus_handle,
        }
    }

    /// 图片区尺寸（不含顶部工具栏）。
    fn area_size(window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        (
            f32::from(vp.width).max(1.),
            (f32::from(vp.height) - TOOLBAR_H).max(1.),
        )
    }

    fn rotated_dims(&self) -> (f32, f32) {
        if self.rotation % 2 == 1 {
            (self.natural.1, self.natural.0)
        } else {
            self.natural
        }
    }

    /// 当前窗口下整张图片刚好完整显示（适应窗口）的比例。
    /// 小图不会被拉大超过原始像素，大图按窗口等比缩小。
    fn fit_scale(&self, window: &Window) -> f32 {
        let (aw, ah) = Self::area_size(window);
        let (nw, nh) = self.rotated_dims();
        let avail_w = (aw - STAGE_PADDING).max(1.);
        let avail_h = (ah - STAGE_PADDING).max(1.);
        (avail_w / nw).min(avail_h / nh).min(1.).max(0.01)
    }

    fn current_scale(&self, window: &Window) -> f32 {
        if self.fit {
            self.fit_scale(window)
        } else {
            self.zoom
        }
    }

    fn center(&self, window: &Window) -> Point<Pixels> {
        let (aw, ah) = Self::area_size(window);
        point(px(aw / 2.), px(TOOLBAR_H + ah / 2.))
    }

    fn inside_image(&self, position: Point<Pixels>, window: &Window) -> bool {
        let (aw, ah) = Self::area_size(window);
        let scale = self.current_scale(window);
        let (nw, nh) = self.rotated_dims();
        let w = nw * scale;
        let h = nh * scale;
        let cx0 = aw / 2. + self.pan.x;
        let cy0 = ah / 2. + self.pan.y;
        let x = f32::from(position.x);
        let y = f32::from(position.y) - TOOLBAR_H;
        x >= cx0 - w / 2. && x <= cx0 + w / 2. && y >= cy0 - h / 2. && y <= cy0 + h / 2.
    }

    fn min_scale(&self, window: &Window) -> f32 {
        (self.fit_scale(window) * 0.2).max(0.01)
    }

    /// 把显示比例改到 `target`，并保持锚点（窗口坐标）下的图片内容不动。
    fn set_scale(
        &mut self,
        target: f32,
        anchor: Point<Pixels>,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) {
        let old = self.current_scale(window);
        let target = target.clamp(self.min_scale(window), MAX_SCALE);
        if (target - old).abs() < 0.0001 {
            return;
        }
        let (aw, ah) = Self::area_size(window);
        let ax = f32::from(anchor.x);
        let ay = f32::from(anchor.y) - TOOLBAR_H;
        let img_cx = aw / 2. + self.pan.x;
        let img_cy = ah / 2. + self.pan.y;
        let ratio = target / old;
        self.pan.x += (ax - img_cx) * (1. - ratio);
        self.pan.y += (ay - img_cy) * (1. - ratio);
        self.fit = false;
        self.zoom = target;
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f32, window: &Window, cx: &mut Context<NoteWindowView>) {
        let old = self.current_scale(window);
        let anchor = self.center(window);
        self.set_scale(old * factor, anchor, window, cx);
    }

    fn actual_size(&mut self, cx: &mut Context<NoteWindowView>) {
        self.fit = false;
        self.zoom = 1.;
        self.pan = point(0., 0.);
        cx.notify();
    }

    fn reset_fit(&mut self, cx: &mut Context<NoteWindowView>) {
        self.fit = true;
        self.pan = point(0., 0.);
        cx.notify();
    }

    fn toggle_double_click(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) {
        let fit = self.fit_scale(window);
        let at_fit = self.fit || (self.zoom - fit).abs() < 0.001;
        if at_fit {
            let target = (fit * 2.).clamp(self.min_scale(window), MAX_SCALE);
            self.set_scale(target, position, window, cx);
        } else {
            self.reset_fit(cx);
        }
    }

    fn ensure_rotated(&mut self, rotation: u8) -> Option<Arc<RenderImage>> {
        if rotation == 0 {
            return None;
        }
        if let Some((cached, image)) = &self.rotated_cache {
            if *cached == rotation {
                return Some(image.clone());
            }
        }
        let bytes = std::fs::read(&self.path).ok()?;
        let decoded = image::load_from_memory(&bytes).ok()?;
        let rotated = match rotation {
            1 => decoded.rotate90(),
            2 => decoded.rotate180(),
            3 => decoded.rotate270(),
            _ => decoded,
        };
        let mut rgba = rotated.into_rgba8();
        // GPUI 的 RenderImage 使用 BGRA 字节序。
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let render = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
        self.rotated_cache = Some((rotation, render.clone()));
        Some(render)
    }

    fn rotate_by(&mut self, delta: i8, cx: &mut Context<NoteWindowView>) {
        let next = ((self.rotation as i8 + delta).rem_euclid(4)) as u8;
        if next != 0 && self.ensure_rotated(next).is_none() {
            // SVG 等无法按像素旋转的格式保持原样。
            return;
        }
        self.rotation = next;
        if next == 0 {
            self.rotated_cache = None;
        }
        self.pan = point(0., 0.);
        cx.notify();
    }

    fn handle_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<NoteWindowView>,
    ) -> ViewerDown {
        if event.button != MouseButton::Left {
            return ViewerDown::None;
        }
        window.focus(&self.focus_handle, cx);
        if !self.inside_image(event.position, window) {
            return ViewerDown::Close;
        }
        if event.click_count >= 2 {
            self.drag = None;
            self.toggle_double_click(event.position, window, cx);
            return ViewerDown::Changed;
        }
        let scale = self.current_scale(window);
        let (nw, nh) = self.rotated_dims();
        let (aw, ah) = Self::area_size(window);
        // 图片放大到超出可视区域时才允许拖拽平移。
        if nw * scale > aw || nh * scale > ah {
            self.drag = Some((event.position, self.pan));
        }
        ViewerDown::None
    }

    fn handle_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<NoteWindowView>) {
        let Some((start, start_pan)) = self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        self.pan = point(
            start_pan.x + f32::from(event.position.x - start.x),
            start_pan.y + f32::from(event.position.y - start.y),
        );
        cx.notify();
    }

    fn handle_up(&mut self) {
        self.drag = None;
    }

    fn handle_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) {
        let notches = match event.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y) / 120.,
            ScrollDelta::Lines(p) => p.y,
        };
        if notches.abs() < 0.001 {
            return;
        }
        let old = self.current_scale(window);
        // 每个滚轮刻度缩放约 22%，操作更细腻。
        let factor = (notches * 0.2).exp();
        self.set_scale(old * factor, event.position, window, cx);
    }

    /// 处理弹层快捷键；返回 `true` 表示按下了 Esc，需要关闭弹层。
    fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) -> bool {
        if event.is_held {
            return false;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        match key.as_str() {
            "escape" => {
                cx.stop_propagation();
                true
            }
            "+" | "=" => {
                cx.stop_propagation();
                self.zoom_by(1.25, window, cx);
                false
            }
            "-" | "_" => {
                cx.stop_propagation();
                self.zoom_by(0.8, window, cx);
                false
            }
            "0" => {
                cx.stop_propagation();
                self.reset_fit(cx);
                false
            }
            "1" => {
                cx.stop_propagation();
                self.actual_size(cx);
                false
            }
            _ => false,
        }
    }

    /// 渲染铺满整个便签窗口的图片查看弹层（遮罩 + 工具栏 + 图片区）。
    pub fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<NoteWindowView>,
    ) -> AnyElement {
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(1.);
        let vh = f32::from(vp.height).max(1.);
        let area_h = (vh - TOOLBAR_H).max(1.);
        let scale = self.current_scale(window);
        let (nw, nh) = self.rotated_dims();
        let disp_w = (nw * scale).max(1.);
        let disp_h = (nh * scale).max(1.);
        let left = vw / 2. + self.pan.x - disp_w / 2.;
        let top = area_h / 2. + self.pan.y - disp_h / 2.;
        let percent = (scale * 100.).round() as i32;

        let rotation = self.rotation;
        let source: ImageSource = match self.ensure_rotated(rotation) {
            Some(render) => ImageSource::Render(render),
            None => self.path.clone().into(),
        };
        let focus = self.focus_handle.clone();

        let title = h_flex()
            .id("note-viewer-title")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .items_center()
            .gap(px(8.))
            .child(icon(IconName::Image, 15., c(0xD3C9BC)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .font_weight(SEMIBOLD)
                    .text_color(c(VIEWER_TEXT))
                    .child(self.title.clone()),
            );

        let zoom_out = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-zoom-out",
            IconName::ZoomOut,
            "缩小（-）",
            |this, window, cx| {
                let old = this.current_scale(window);
                this.set_scale(old * 0.8, this.center(window), window, cx);
            },
        );
        let zoom_in = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-zoom-in",
            IconName::ZoomIn,
            "放大（+）",
            |this, window, cx| {
                let old = this.current_scale(window);
                this.set_scale(old * 1.25, this.center(window), window, cx);
            },
        );
        let fit_button = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-fit",
            IconName::Scan,
            "适应窗口（0）",
            |this, _window, cx| this.reset_fit(cx),
        );
        let actual = viewer_label_button(
            cx,
            &focus,
            "note-viewer-actual",
            "1:1",
            "原始尺寸（1）",
            |this, _window, cx| this.actual_size(cx),
        );
        let rotate_left = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-rotate-left",
            IconName::RotateCcw,
            "向左旋转 90°",
            |this, _window, cx| this.rotate_by(-1, cx),
        );
        let rotate_right = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-rotate-right",
            IconName::RotateCw,
            "向右旋转 90°",
            |this, _window, cx| this.rotate_by(1, cx),
        );
        let close = Button::new("note-viewer-close")
            .custom(tool_variant(cx))
            .size(px(26.))
            .rounded(px(7.))
            .cursor_pointer()
            .tooltip(SharedString::from("关闭（Esc）"))
            .icon(icon(IconName::X, 15., c(VIEWER_ICON)))
            .on_click(cx.listener(|this: &mut NoteWindowView, _: &ClickEvent, window, cx| {
                this.close_image_viewer(window, cx);
            }));

        let divider = || div().w(px(1.)).h(px(18.)).mx(px(2.)).bg(c(VIEWER_LINE));

        let header = h_flex()
            .id("note-viewer-bar")
            .h(px(TOOLBAR_H))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .pl(px(10.))
            .pr(px(6.))
            .bg(c(VIEWER_BAR))
            .border_b_1()
            .border_color(c(VIEWER_LINE))
            .child(title)
            .child(zoom_out)
            .child(
                div()
                    .w(px(42.))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .text_color(c(VIEWER_MUTED))
                    .child(format!("{percent}%")),
            )
            .child(zoom_in)
            .child(fit_button)
            .child(actual)
            .child(divider())
            .child(rotate_left)
            .child(rotate_right)
            .child(divider())
            .child(close);

        let stage = div()
            .id("note-viewer-stage")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(c(VIEWER_BG))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this: &mut NoteWindowView, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let down = this
                        .image_viewer
                        .as_mut()
                        .map(|viewer| viewer.handle_down(event, window, cx));
                    match down {
                        Some(ViewerDown::Close) => this.close_image_viewer(window, cx),
                        Some(ViewerDown::Changed) => cx.notify(),
                        _ => {}
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(|this: &mut NoteWindowView, event: &MouseMoveEvent, _window, cx| {
                    if let Some(viewer) = this.image_viewer.as_mut() {
                        viewer.handle_move(event, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this: &mut NoteWindowView, _event: &MouseUpEvent, _window, _cx| {
                    if let Some(viewer) = this.image_viewer.as_mut() {
                        viewer.handle_up();
                    }
                }),
            )
            .on_scroll(
                cx.listener(|this: &mut NoteWindowView, event: &ScrollEvent, window, cx| {
                    // 滚轮只缩放弹层里的图片，不向下传导致便签正文跟着滚动。
                    cx.stop_propagation();
                    if let Some(viewer) = this.image_viewer.as_mut() {
                        viewer.handle_scroll(event, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(disp_w))
                    .h(px(disp_h))
                    .cursor_pointer()
                    .child(
                        gpui_kit::img(source)
                            .w_full()
                            .h_full()
                            .object_fit(gpui_kit::ObjectFit::Contain),
                    ),
            );

        v_flex()
            .id("note-image-viewer")
            .absolute()
            .inset_0()
            .size_full()
            .font_family(ui_font_family())
            .bg(c(VIEWER_BG))
            .text_color(c(VIEWER_TEXT))
            .track_focus(&self.focus_handle)
            .on_key_down(
                cx.listener(|this: &mut NoteWindowView, event: &KeyDownEvent, window, cx| {
                    let close = this
                        .image_viewer
                        .as_mut()
                        .map(|viewer| viewer.handle_key(event, window, cx))
                        .unwrap_or(false);
                    if close {
                        this.close_image_viewer(window, cx);
                    }
                }),
            )
            // 铺满窗口的遮罩：拦住所有点击与滚轮，避免穿透到后面的便签内容。
            .on_mouse_down(MouseButton::Left, |_, _window, cx| {
                cx.stop_propagation();
            })
            .on_scroll(cx.listener(
                |_this: &mut NoteWindowView, _event: &ScrollEvent, _window, cx| {
                    cx.stop_propagation();
                },
            ))
            .child(header)
            .child(stage)
            .into_any_element()
    }
}

fn tool_variant(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(c(VIEWER_BAR).opacity(0.))
        .foreground(c(VIEWER_MUTED))
        .hover_foreground(c(VIEWER_TEXT))
        .hover(c(VIEWER_HOVER))
        .active(c(0x4A423A))
}

fn viewer_icon_button(
    cx: &mut Context<NoteWindowView>,
    focus: &FocusHandle,
    id: &'static str,
    icon_name: IconName,
    tip: &'static str,
    on_click: impl Fn(&mut ViewerState, &mut Window, &mut Context<NoteWindowView>) + 'static,
) -> Button {
    let focus = focus.clone();
    Button::new(id)
        .custom(tool_variant(cx))
        .size(px(26.))
        .rounded(px(7.))
        .cursor_pointer()
        .tooltip(SharedString::from(tip))
        .icon(icon(icon_name, 15., c(VIEWER_ICON)))
        .on_click(
            cx.listener(move |this: &mut NoteWindowView, _: &ClickEvent, window, cx| {
                window.focus(&focus, cx);
                if let Some(viewer) = this.image_viewer.as_mut() {
                    on_click(viewer, window, cx);
                }
                cx.notify();
            }),
        )
}

fn viewer_label_button(
    cx: &mut Context<NoteWindowView>,
    focus: &FocusHandle,
    id: &'static str,
    label: &'static str,
    tip: &'static str,
    on_click: impl Fn(&mut ViewerState, &mut Window, &mut Context<NoteWindowView>) + 'static,
) -> Button {
    let focus = focus.clone();
    Button::new(id)
        .custom(tool_variant(cx))
        .h(px(26.))
        .px(px(7.))
        .rounded(px(7.))
        .cursor_pointer()
        .tooltip(SharedString::from(tip))
        .label(label)
        .on_click(
            cx.listener(move |this: &mut NoteWindowView, _: &ClickEvent, window, cx| {
                window.focus(&focus, cx);
                if let Some(viewer) = this.image_viewer.as_mut() {
                    on_click(viewer, window, cx);
                }
                cx.notify();
            }),
        )
}
