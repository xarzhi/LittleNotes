//! 图片查看器：在便签窗口内双击图片后打开的模态弹层，覆盖便签标题栏以外的
//! 整个窗口区域。底部工具栏提供缩放、旋转与关闭，左右箭头或方向键浏览当前
//! 便签里的其他图片；滚轮以鼠标位置为锚点平滑缩放（带过渡动画）、按住图片
//! 拖动平移、双击切换缩放、Esc 或点击图片外空白关闭。弹层不遮挡标题栏，
//! 查看图片时仍然可以拖动便签窗口。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::StyledImage as _;
use gpui_kit::*;

use crate::images;
use crate::note_window::NoteWindowView;
use crate::theme::{SEMIBOLD, c, ui_font_family};
use crate::ui::icon;

/// 便签窗口标题栏高度：弹层从标题栏下方开始，标题栏保持可拖动窗口。
const NOTE_HEADER_H: f32 = 38.;
/// 底部工具栏高度。
const TOOLBAR_H: f32 = 46.;
/// 缩放上限（相对于图片原始像素的倍数）。
const MAX_SCALE: f32 = 8.;
/// 图片区四周的视觉留白。
const STAGE_PADDING: f32 = 24.;
/// 滚轮每个刻度（一「格」）的缩放量：exp(0.1) ≈ 1.105 倍，缩放细腻平滑。
const WHEEL_ZOOM_STEP: f32 = 0.10;
/// 缩放过渡动画时长。
const ZOOM_ANIM_MS: u64 = 150;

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

/// 画廊里的一张图片：路径、弹层工具栏标题与（可选的）原始像素尺寸。
#[derive(Clone)]
pub struct GalleryItem {
    pub path: PathBuf,
    pub title: String,
    pub dims: Option<(u32, u32)>,
}

/// 缩放过渡动画：从当前显示状态平滑过渡到新的目标状态。
struct ZoomAnim {
    from_scale: f32,
    from_pan: Point<f32>,
    to_scale: f32,
    to_pan: Point<f32>,
    start: Instant,
    duration: Duration,
}

/// 便签窗口内的图片查看弹层状态，由 [`NoteWindowView`] 持有。
pub struct ViewerState {
    /// 当前便签里按正文顺序排列的全部图片，供左右箭头切换。
    gallery: Vec<GalleryItem>,
    index: usize,
    path: PathBuf,
    title: SharedString,
    /// 图片的原始像素尺寸（旋转前）。
    natural: (f32, f32),
    /// 顺时针旋转的 90° 步数：0..=3。
    rotation: u8,
    /// `true` 时按窗口大小自适应显示；`false` 时使用 `zoom`。
    fit: bool,
    /// 相对于原始像素的目标显示比例（`1.0` = 100%）。
    zoom: f32,
    /// 相对图片区中心的目标平移量（像素）。
    pan: Point<f32>,
    /// 拖拽起点与起始平移量。
    drag: Option<(Point<Pixels>, Point<f32>)>,
    /// 旋转后的缓存图像（避免每帧重复解码）。
    rotated_cache: Option<(u8, Arc<RenderImage>)>,
    /// 缩放过渡动画状态。
    anim: Option<ZoomAnim>,
    /// 动画代号：每次开始新动画 / 取消动画都会递增，旧任务据此退出。
    anim_gen: u64,
    /// 弹层的焦点句柄：打开时聚焦它，键盘（Esc / 方向键 / 缩放）才由弹层响应。
    focus_handle: FocusHandle,
}

impl ViewerState {
    /// 创建查看弹层；`gallery` 为空时返回 `None`。
    pub fn new(gallery: Vec<GalleryItem>, index: usize, focus_handle: FocusHandle) -> Option<Self> {
        let index = index.min(gallery.len().checked_sub(1)?);
        let item = gallery.get(index)?;
        let natural = Self::natural_for(&item.path, item.dims);
        Some(Self {
            path: item.path.clone(),
            title: item.title.clone().into(),
            natural,
            rotation: 0,
            fit: true,
            zoom: 1.,
            pan: point(0., 0.),
            drag: None,
            rotated_cache: None,
            anim: None,
            anim_gen: 0,
            focus_handle,
            gallery,
            index,
        })
    }

    fn natural_for(path: &Path, dims: Option<(u32, u32)>) -> (f32, f32) {
        dims.filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| (w as f32, h as f32))
            .or_else(|| {
                std::fs::read(path)
                    .ok()
                    .and_then(|bytes| images::image_size(&bytes))
                    .map(|(w, h)| (w as f32, h as f32))
            })
            .filter(|(w, h)| *w > 0. && *h > 0.)
            .unwrap_or((960., 640.))
    }

    fn gallery_len(&self) -> usize {
        self.gallery.len()
    }

    /// 切换到画廊里的另一张图片（左右箭头循环切换）。
    fn step(&mut self, delta: i32, cx: &mut Context<NoteWindowView>) {
        let count = self.gallery.len();
        if count < 2 {
            return;
        }
        let next = ((self.index as i32 + delta).rem_euclid(count as i32)) as usize;
        if next == self.index {
            return;
        }
        let Some(item) = self.gallery.get(next).cloned() else {
            return;
        };
        self.index = next;
        self.path = item.path;
        self.title = item.title.into();
        self.natural = Self::natural_for(&self.path, item.dims);
        self.rotation = 0;
        self.fit = true;
        self.zoom = 1.;
        self.pan = point(0., 0.);
        self.drag = None;
        self.rotated_cache = None;
        self.anim = None;
        self.anim_gen = self.anim_gen.wrapping_add(1);
        cx.notify();
    }

    /// 图片区尺寸（不含便签标题栏与底部工具栏）。
    fn area_size(window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        (
            f32::from(vp.width).max(1.),
            (f32::from(vp.height) - NOTE_HEADER_H - TOOLBAR_H).max(1.),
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

    /// 目标显示比例（动画进行中时是动画的终点）。
    fn current_scale(&self, window: &Window) -> f32 {
        if self.fit {
            self.fit_scale(window)
        } else {
            self.zoom
        }
    }

    /// 当前帧实际用于绘制的比例与平移量：有过渡动画时按缓动插值。
    fn display_state(&self, window: &Window) -> (f32, Point<f32>) {
        if let Some(anim) = &self.anim {
            let elapsed = anim.start.elapsed().as_secs_f32();
            let progress = (elapsed / anim.duration.as_secs_f32()).clamp(0., 1.);
            // ease-out cubic
            let t = 1. - (1. - progress).powi(3);
            let scale = if anim.from_scale > 0. && anim.to_scale > 0. {
                anim.from_scale * (anim.to_scale / anim.from_scale).powf(t)
            } else {
                anim.to_scale
            };
            let pan = point(
                anim.from_pan.x + (anim.to_pan.x - anim.from_pan.x) * t,
                anim.from_pan.y + (anim.to_pan.y - anim.from_pan.y) * t,
            );
            (scale, pan)
        } else {
            (self.current_scale(window), self.pan)
        }
    }

    /// 图片区中心（窗口坐标，供缩放锚点使用）。
    fn center(&self, window: &Window) -> Point<Pixels> {
        let (aw, ah) = Self::area_size(window);
        point(px(aw / 2.), px(NOTE_HEADER_H + ah / 2.))
    }

    fn inside_image(&self, position: Point<Pixels>, window: &Window) -> bool {
        let (aw, ah) = Self::area_size(window);
        let (scale, pan) = self.display_state(window);
        let (nw, nh) = self.rotated_dims();
        let w = nw * scale;
        let h = nh * scale;
        let cx0 = aw / 2. + pan.x;
        let cy0 = ah / 2. + pan.y;
        let x = f32::from(position.x);
        let y = f32::from(position.y) - NOTE_HEADER_H;
        x >= cx0 - w / 2. && x <= cx0 + w / 2. && y >= cy0 - h / 2. && y <= cy0 + h / 2.
    }

    fn min_scale(&self, window: &Window) -> f32 {
        (self.fit_scale(window) * 0.2).max(0.01)
    }

    /// 指针是否落在左右切换箭头上（窗口坐标）。
    /// 箭头是图片区之上的独立按钮，底下的图片区收不到鼠标事件时不能把点击当成
    /// 「点空白关闭」。
    fn inside_nav(&self, position: Point<Pixels>, window: &Window) -> bool {
        if self.gallery.len() < 2 {
            return false;
        }
        let (vw, ah) = Self::area_size(window);
        let nav_top = NOTE_HEADER_H + ((ah - 40.) / 2.).max(8.);
        let x = f32::from(position.x);
        let y = f32::from(position.y);
        if y < nav_top || y > nav_top + 40. {
            return false;
        }
        (x >= 12. && x <= 52.) || (x >= vw - 52. && x <= vw - 12.)
    }

    /// 启动缩放过渡动画，并在后台按帧通知重绘直到结束。
    fn animate_to(
        &mut self,
        from_scale: f32,
        from_pan: Point<f32>,
        to_scale: f32,
        to_pan: Point<f32>,
        cx: &mut Context<NoteWindowView>,
    ) {
        self.anim = Some(ZoomAnim {
            from_scale,
            from_pan,
            to_scale,
            to_pan,
            start: Instant::now(),
            duration: Duration::from_millis(ZOOM_ANIM_MS),
        });
        self.anim_gen = self.anim_gen.wrapping_add(1);
        let generation = self.anim_gen;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let running = this.update(cx, |this, cx| {
                    let Some(viewer) = this.image_viewer.as_mut() else {
                        return false;
                    };
                    if viewer.anim_gen != generation {
                        return false;
                    }
                    let done = viewer
                        .anim
                        .as_ref()
                        .map_or(true, |anim| anim.start.elapsed() >= anim.duration);
                    if done {
                        viewer.anim = None;
                    }
                    cx.notify();
                    !done
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// 结束正在进行的过渡动画，并把当前插值出的显示状态固化为目标状态。
    fn freeze_display(&mut self, window: &Window) {
        if self.anim.is_some() {
            let (scale, pan) = self.display_state(window);
            self.anim = None;
            self.anim_gen = self.anim_gen.wrapping_add(1);
            self.fit = false;
            self.zoom = scale;
            self.pan = pan;
        }
    }

    /// 把显示比例改到 `target`，并保持锚点（窗口坐标）下的图片内容不动。
    fn set_scale(
        &mut self,
        target: f32,
        anchor: Point<Pixels>,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) {
        let target = target.clamp(self.min_scale(window), MAX_SCALE);
        let old = self.current_scale(window);
        if (target - old).abs() < 0.0001 {
            return;
        }
        let (from_scale, from_pan) = self.display_state(window);
        let (aw, ah) = Self::area_size(window);
        let ax = f32::from(anchor.x);
        let ay = f32::from(anchor.y) - NOTE_HEADER_H;
        let img_cx = aw / 2. + self.pan.x;
        let img_cy = ah / 2. + self.pan.y;
        let ratio = target / old;
        let new_pan = point(
            self.pan.x + (ax - img_cx) * (1. - ratio),
            self.pan.y + (ay - img_cy) * (1. - ratio),
        );
        self.fit = false;
        self.zoom = target;
        self.pan = new_pan;
        self.animate_to(from_scale, from_pan, target, new_pan, cx);
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f32, window: &Window, cx: &mut Context<NoteWindowView>) {
        let old = self.current_scale(window);
        self.set_scale(old * factor, self.center(window), window, cx);
    }

    /// 回到 1:1 原始像素尺寸（居中）。
    fn actual_size(&mut self, window: &Window, cx: &mut Context<NoteWindowView>) {
        let (from_scale, from_pan) = self.display_state(window);
        if !self.fit && (self.zoom - 1.).abs() < 0.0001 {
            return;
        }
        self.fit = false;
        self.zoom = 1.;
        self.pan = point(0., 0.);
        self.animate_to(from_scale, from_pan, 1., point(0., 0.), cx);
        cx.notify();
    }

    /// 适应窗口并居中。
    fn reset_fit(&mut self, window: &Window, cx: &mut Context<NoteWindowView>) {
        let fit = self.fit_scale(window);
        let (from_scale, from_pan) = self.display_state(window);
        let already_fit = self.fit
            && (from_pan.x.abs() < 0.01 && from_pan.y.abs() < 0.01)
            && (from_scale - fit).abs() < 0.0005;
        self.fit = true;
        self.zoom = fit;
        self.pan = point(0., 0.);
        if !already_fit {
            self.animate_to(from_scale, from_pan, fit, point(0., 0.), cx);
        }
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
            self.reset_fit(window, cx);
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

    fn rotate_by(
        &mut self,
        delta: i8,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) {
        let next = ((self.rotation as i8 + delta).rem_euclid(4)) as u8;
        if next != 0 && self.ensure_rotated(next).is_none() {
            // SVG 等无法按像素旋转的格式保持原样。
            return;
        }
        self.freeze_display(window);
        self.rotation = next;
        if next == 0 {
            self.rotated_cache = None;
        }
        self.anim = None;
        self.anim_gen = self.anim_gen.wrapping_add(1);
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
        if self.inside_nav(event.position, window) {
            self.drag = None;
            return ViewerDown::None;
        }
        if !self.inside_image(event.position, window) {
            return ViewerDown::Close;
        }
        if event.click_count >= 2 {
            self.drag = None;
            self.toggle_double_click(event.position, window, cx);
            return ViewerDown::Changed;
        }
        self.freeze_display(window);
        // 按住图片即可拖动平移（不论当前是否超出可视区域）。
        self.drag = Some((event.position, self.pan));
        ViewerDown::Changed
    }

    fn handle_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<NoteWindowView>) {
        let Some((start, start_pan)) = self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            cx.notify();
            return;
        }
        self.pan = point(
            start_pan.x + f32::from(event.position.x - start.x),
            start_pan.y + f32::from(event.position.y - start.y),
        );
        cx.notify();
    }

    fn handle_up(&mut self, cx: &mut Context<NoteWindowView>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn handle_scroll(
        &mut self,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<NoteWindowView>,
    ) {
        let notches = match event.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y) / 120.,
            // Windows 平台一个滚轮刻度通常换算成 3 行（系统设置），这里折算回「格」，
            // 保证每滚一格只缩放约 10%。
            ScrollDelta::Lines(p) => p.y / 3.,
        };
        if notches.abs() < 0.001 {
            return;
        }
        let old = self.current_scale(window);
        // 每个滚轮刻度约 10%（此前一格会被当成多行导致一次放大 80% 以上）。
        let factor = (notches.clamp(-12., 12.) * WHEEL_ZOOM_STEP).exp();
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
            "left" | "arrowleft" => {
                cx.stop_propagation();
                self.step(-1, cx);
                false
            }
            "right" | "arrowright" => {
                cx.stop_propagation();
                self.step(1, cx);
                false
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
                self.reset_fit(window, cx);
                false
            }
            "1" => {
                cx.stop_propagation();
                self.actual_size(window, cx);
                false
            }
            _ => false,
        }
    }

    /// 渲染覆盖便签标题栏以外区域的图片查看弹层（图片区 + 底部工具栏 + 左右切换箭头）。
    pub fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<NoteWindowView>,
    ) -> AnyElement {
        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(1.);
        let vh = f32::from(vp.height).max(1.);
        let stage_h = (vh - NOTE_HEADER_H - TOOLBAR_H).max(1.);
        let (scale, pan) = self.display_state(window);
        let (nw, nh) = self.rotated_dims();
        let disp_w = (nw * scale).max(1.);
        let disp_h = (nh * scale).max(1.);
        let left = vw / 2. + pan.x - disp_w / 2.;
        let top = stage_h / 2. + pan.y - disp_h / 2.;
        let percent = (scale * 100.).round() as i32;
        let count = self.gallery_len();
        let index = self.index;
        let dragging = self.drag.is_some();
        let title_text = if count > 1 {
            format!("{} · {}/{}", self.title, index + 1, count)
        } else {
            self.title.to_string()
        };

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
                    .child(title_text),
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
            |this, window, cx| this.reset_fit(window, cx),
        );
        let actual = viewer_label_button(
            cx,
            &focus,
            "note-viewer-actual",
            "1:1",
            "原始尺寸（1）",
            |this, window, cx| this.actual_size(window, cx),
        );
        let rotate_left = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-rotate-left",
            IconName::RotateCcw,
            "向左旋转 90°",
            |this, window, cx| this.rotate_by(-1, window, cx),
        );
        let rotate_right = viewer_icon_button(
            cx,
            &focus,
            "note-viewer-rotate-right",
            IconName::RotateCw,
            "向右旋转 90°",
            |this, window, cx| this.rotate_by(1, window, cx),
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

        // 工具栏放在底部，贴近窗口下沿。
        let toolbar = h_flex()
            .id("note-viewer-bar")
            .h(px(TOOLBAR_H))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .pl(px(10.))
            .pr(px(6.))
            .bg(c(VIEWER_BAR))
            .border_t_1()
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

        let image_container = div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(disp_w))
            .h(px(disp_h));
        let image_container = if dragging {
            image_container.cursor_grabbing()
        } else {
            image_container.cursor_grab()
        };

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
                cx.listener(|this: &mut NoteWindowView, _event: &MouseUpEvent, _window, cx| {
                    if let Some(viewer) = this.image_viewer.as_mut() {
                        viewer.handle_up(cx);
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
                image_container.child(
                    gpui_kit::img(source)
                        .w_full()
                        .h_full()
                        .object_fit(gpui_kit::ObjectFit::Contain),
                ),
            );

        // 左右切换箭头：多张图片时悬浮在图片区两侧中间。
        let nav_top = ((stage_h - 40.) / 2.).max(8.);
        let nav = if count > 1 {
            let prev_focus = focus.clone();
            let prev = Button::new("note-viewer-prev")
                .custom(nav_variant(cx))
                .size(px(40.))
                .rounded(px(20.))
                .cursor_pointer()
                .tooltip(SharedString::from("上一张（←）"))
                .icon(icon(IconName::ChevronLeft, 22., c(VIEWER_TEXT)))
                .on_click(cx.listener(move |this: &mut NoteWindowView, _: &ClickEvent, window, cx| {
                    window.focus(&prev_focus, cx);
                    if let Some(viewer) = this.image_viewer.as_mut() {
                        viewer.step(-1, cx);
                    }
                }));
            let next_focus = focus.clone();
            let next = Button::new("note-viewer-next")
                .custom(nav_variant(cx))
                .size(px(40.))
                .rounded(px(20.))
                .cursor_pointer()
                .tooltip(SharedString::from("下一张（→）"))
                .icon(icon(IconName::ChevronRight, 22., c(VIEWER_TEXT)))
                .on_click(cx.listener(move |this: &mut NoteWindowView, _: &ClickEvent, window, cx| {
                    window.focus(&next_focus, cx);
                    if let Some(viewer) = this.image_viewer.as_mut() {
                        viewer.step(1, cx);
                    }
                }));
            Some((
                div()
                    .absolute()
                    .left(px(12.))
                    .top(px(nav_top))
                    .child(prev)
                    .into_any_element(),
                div()
                    .absolute()
                    .right(px(12.))
                    .top(px(nav_top))
                    .child(next)
                    .into_any_element(),
            ))
        } else {
            None
        };

        let mut root = v_flex()
            .id("note-image-viewer")
            .absolute()
            .top(px(NOTE_HEADER_H))
            .left(px(0.))
            .right(px(0.))
            .bottom(px(0.))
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
            // 拦住弹层范围内的事件，避免穿透到后面的便签工具栏与正文。
            .on_mouse_down(MouseButton::Left, |_, _window, cx| {
                cx.stop_propagation();
            })
            .on_scroll(cx.listener(
                |_this: &mut NoteWindowView, _event: &ScrollEvent, _window, cx| {
                    cx.stop_propagation();
                },
            ))
            .child(stage)
            .child(toolbar);
        if let Some((prev, next)) = nav {
            root = root.child(prev).child(next);
        }
        root.into_any_element()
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

/// 左右切换箭头：半透明深色圆钮，悬浮在图片区两侧。
fn nav_variant(cx: &App) -> ButtonCustomVariant {
    ButtonCustomVariant::new(cx)
        .color(c(0x000000).opacity(0.45))
        .foreground(c(VIEWER_TEXT))
        .hover_foreground(c(0xFFFFFF))
        .hover(c(0x000000).opacity(0.72))
        .active(c(0x000000).opacity(0.86))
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
