//! 便签的可视化富文本排版：把「纯文本 + 样式区间」排成一行行文字，供画布绘制，
//! 并提供光标定位与鼠标命中测试。
//!
//! 编辑体验的「所见即所得」来自这里：加粗、颜色、链接等样式直接画在文字上；
//! 引用前缀 `> ` 隐藏后画成左侧竖线；待办前缀 `☐ ` / `☑ ` 隐藏后画成可点击的
//! 复选框；独占一行的图片标记隐藏后直接显示图片。用户永远看不到标记符号。

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::*;

use crate::images;
use crate::richtext::{self, SpanStyle, StyleSpan};
use crate::theme::c;

pub const FONT_SIZE: f32 = 14.5;
pub const LINE_HEIGHT: f32 = 25.;
const EMPTY_LINE_HEIGHT: f32 = 16.;
const IMAGE_GAP: f32 = 10.;
const IMAGE_CAPTION: f32 = 20.;
/// 图片最大显示高度（像素）在默认窗口高度下的基准值，可在设置页「编辑细节」中调整。
/// 实际显示时会乘以「当前窗口视口高度 / 默认便签窗口高度（550px）」，因此窗口越大图片越大。
static MAX_IMAGE_H: AtomicU32 = AtomicU32::new(240);
/// 计算最大图片高度时对应的默认便签窗口高度（与 `NoteSize::Medium::dimensions()` 一致）。
const REFERENCE_WINDOW_H: f32 = 550.;

/// 设置图片最大显示高度的基准值（80–800px，超出范围会被夹取）。
pub fn set_max_image_height(height: f32) {
    MAX_IMAGE_H.store(height.clamp(80., 800.) as u32, Ordering::Relaxed);
}

/// 当前生效的图片最大显示高度基准值。
pub fn max_image_height() -> f32 {
    MAX_IMAGE_H.load(Ordering::Relaxed) as f32
}

/// 按内容区宽度与最大高度等比缩放图片，并计算水平居中后的左边距。
///
/// 返回 `(显示宽度, 显示高度, 左边距)`。图片会尽量占满内容区宽度（小图也会随窗口放大），
/// 高度受 `max_height` 约束；因高度受限而变窄时，左右留出相等边距实现居中。
pub fn fit_image(
    natural_w: f32,
    natural_h: f32,
    content_width: f32,
    max_height: f32,
) -> (f32, f32, f32) {
    if natural_w <= 0. || natural_h <= 0. || content_width <= 0. {
        return (0., 0., 0.);
    }
    let max_height = max_height.max(1.);
    let scale = (content_width / natural_w).min(max_height / natural_h);
    let width = (natural_w * scale).min(content_width);
    let height = natural_h * scale;
    let left = ((content_width - width) / 2.).max(0.);
    (width, height, left)
}
const TODO_INDENT: f32 = 22.;
const QUOTE_INDENT: f32 = 12.;

/// 一行的类型（块级格式）。
#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Text,
    Quote,
    Todo {
        checked: bool,
        line_index: usize,
        /// 软换行后的后续行不再重复绘制复选框。
        first: bool,
    },
    Image {
        target: String,
        alt: String,
        width: f32,
        height: f32,
        /// 相对内容区左边的水平偏移（居中后图片本身的左边距）。
        left: f32,
        missing: bool,
    },
}

#[derive(Clone)]
pub struct Row {
    pub y: Pixels,
    pub height: Pixels,
    pub kind: RowKind,
    /// 文字相对内容区左边的缩进（待办为复选框留位、引用为竖线留位）。
    pub indent: Pixels,
    /// 该行在正文里对应的字节区间。
    pub range: Range<usize>,
    pub shaped: Option<ShapedLine>,
    pub line_height: Pixels,
}

/// 选中区域的矩形（相对内容区左上角）。
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: Pixels,
    pub y: Pixels,
    pub w: Pixels,
    pub h: Pixels,
}

pub struct EditorLayout {
    pub rows: Vec<Row>,
    pub total_height: Pixels,
    pub width: Pixels,
    pub placeholder: Option<ShapedLine>,
}

impl EditorLayout {
    /// 尚未完成首次排版时使用的空排版。
    pub fn empty() -> Self {
        Self {
            rows: Vec::new(),
            total_height: px(0.),
            width: px(0.),
            placeholder: None,
        }
    }
}

#[derive(Clone)]
pub struct LayoutColors {
    pub ink: Hsla,
    pub muted: Hsla,
    pub link: Hsla,
    pub highlight_ink: Hsla,
    pub accent: Hsla,
    pub selection: Hsla,
    pub caret: Hsla,
}

/// 解析图片目标到磁盘路径，并读取（并缓存）图片尺寸。
pub struct ImageResolver<'a> {
    pub images_dir: &'a Path,
    pub cache: &'a mut HashMap<String, Option<(u32, u32)>>,
}

impl ImageResolver<'_> {
    pub fn path_of(&self, target: &str) -> PathBuf {
        images::resolve_target(self.images_dir, target)
    }

    pub fn dims_of(&mut self, target: &str) -> Option<(u32, u32)> {
        if let Some(hit) = self.cache.get(target) {
            return *hit;
        }
        let path = self.path_of(target);
        let dims = std::fs::read(&path)
            .ok()
            .and_then(|bytes| images::image_size(&bytes));
        self.cache.insert(target.to_string(), dims);
        dims
    }
}

fn make_font(family: &SharedString, bold: bool, italic: bool) -> Font {
    Font {
        family: family.clone(),
        weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn make_run(
    len: usize,
    family: &SharedString,
    style: Option<&SpanStyle>,
    base_color: Hsla,
    base_italic: bool,
    base_strike: bool,
    colors: &LayoutColors,
) -> TextRun {
    let default = SpanStyle::default();
    let style = style.unwrap_or(&default);
    let is_link = style.link.is_some();
    let color = if is_link {
        colors.link
    } else if let Some(hex) = style.color {
        c(hex)
    } else if style.background.is_some() {
        colors.highlight_ink
    } else {
        base_color
    };
    let underline = style.underline || is_link;
    let strike = style.strike || base_strike;
    let bold = style.bold;
    let italic = style.italic || base_italic;
    TextRun {
        len,
        font: make_font(family, bold, italic),
        color,
        background_color: style.background.map(c),
        underline: underline.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        }),
        strikethrough: strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: Some(color),
        }),
    }
}

/// 为 `text[range]` 生成按样式切分的绘制片段。
#[allow(clippy::too_many_arguments)]
fn runs_for(
    styles: &[StyleSpan],
    range: Range<usize>,
    family: &SharedString,
    base_color: Hsla,
    base_italic: bool,
    base_strike: bool,
    colors: &LayoutColors,
) -> Vec<TextRun> {
    let mut runs: Vec<TextRun> = Vec::new();
    let mut pos = range.start;
    while pos < range.end {
        let covering = styles
            .iter()
            .find(|span| span.start <= pos && pos < span.end)
            .map(|span| &span.style);
        let next = styles
            .iter()
            .filter_map(|span| {
                if span.start > pos {
                    Some(span.start)
                } else if span.end > pos {
                    Some(span.end)
                } else {
                    None
                }
            })
            .min()
            .unwrap_or(range.end)
            .min(range.end);
        let len = next.saturating_sub(pos);
        if len == 0 {
            break;
        }
        runs.push(make_run(len, family, covering, base_color, base_italic, base_strike, colors));
        pos = next;
    }
    runs
}

impl EditorLayout {
    /// 光标字节位置 → `(行索引, 相对内容区左上角的 x, y)`。
    pub fn index_to_point(&self, index: usize) -> (usize, Pixels, Pixels) {
        if self.rows.is_empty() {
            return (0, px(0.), px(0.));
        }
        let mut row_idx = self
            .rows
            .iter()
            .position(|row| row.range.start <= index && index < row.range.end);
        if row_idx.is_none() {
            // 空行（没有 shaped line）且光标正好落在它的区间上。
            row_idx = self.rows.iter().position(|row| {
                row.shaped.is_none() && row.range.start <= index && index <= row.range.end
            });
        }
        let row_idx = row_idx.unwrap_or_else(|| {
            self.rows
                .iter()
                .rposition(|row| row.range.start <= index)
                .unwrap_or(0)
        });
        let row = &self.rows[row_idx];
        let x = match &row.shaped {
            Some(line) => {
                let local = index.clamp(row.range.start, row.range.end) - row.range.start;
                row.indent + line.x_for_index(local)
            }
            None => row.indent,
        };
        (row_idx, x, row.y)
    }

    /// 内容区内的坐标 → 最近的字符字节位置。
    pub fn point_to_index(&self, x: Pixels, y: Pixels) -> usize {
        let Some(last) = self.rows.last() else {
            return 0;
        };
        let y = y.max(px(0.));
        // 点在最后一行内容下方的空白处：光标放到全文末尾（最后一个字后面）。
        if y >= last.y + last.height {
            return last.range.end;
        }
        let row_idx = self
            .rows
            .iter()
            .position(|row| y < row.y + row.height)
            .unwrap_or(self.rows.len() - 1);
        let row = &self.rows[row_idx];
        if matches!(row.kind, RowKind::Image { .. }) {
            // 点在图片上：把光标放到图片下一行行首；图片是最后一行时放到文末。
            return if row_idx + 1 < self.rows.len() {
                row.range.end + 1
            } else {
                row.range.end
            };
        }
        self.row_point_to_index(row, x)
    }

    pub fn row_point_to_index(&self, row: &Row, x: Pixels) -> usize {
        if matches!(row.kind, RowKind::Image { .. }) {
            return row.range.end;
        }
        let local_x = x - row.indent;
        if local_x <= px(0.) {
            return row.range.start;
        }
        match &row.shaped {
            Some(line) => {
                let idx = line.closest_index_for_x(local_x);
                row.range.start + idx.min(row.range.end - row.range.start)
            }
            None => row.range.start,
        }
    }

    /// 计算选中区域需要绘制的矩形列表。
    pub fn selection_rects(&self, selection: Range<usize>, text_len: usize) -> Vec<Rect> {
        let mut rects = Vec::new();
        if selection.start >= selection.end {
            return rects;
        }
        for (index, row) in self.rows.iter().enumerate() {
            if matches!(row.kind, RowKind::Image { .. }) {
                continue;
            }
            let row_start = row.range.start;
            let row_end = row.range.end;
            let overlaps = selection.start < row_end && selection.end > row_start;
            let empty_line_hit = row.shaped.is_none()
                && row_start == row_end
                && selection.start <= row_start
                && row_start < selection.end;
            if !overlaps && !empty_line_hit {
                continue;
            }
            // 这一行是否是所在逻辑行的最后一段（其后紧跟换行符）。
            let is_last_of_line = match self.rows.get(index + 1) {
                None => true,
                Some(next) => {
                    next.range.start != row_end
                        || next.range.end == next.range.start
                        || matches!(next.kind, RowKind::Image { .. })
                }
            };
            let covers_newline =
                is_last_of_line && selection.start <= row_end && selection.end > row_end && row_end < text_len;

            let x_at = |local: usize| -> Pixels {
                match &row.shaped {
                    Some(line) => row.indent + line.x_for_index(local.min(row.range.len())),
                    None => row.indent,
                }
            };
            let lo = selection.start.clamp(row_start, row_end) - row_start;
            let hi = selection.end.clamp(row_start, row_end) - row_start;
            let x1 = x_at(lo);
            let mut x2 = if covers_newline {
                self.width
            } else {
                x_at(hi)
            };
            let visible = row.height.min(px(LINE_HEIGHT));
            let top = row.y + (row.height - visible) / 2.;
            if empty_line_hit && x2 <= x1 {
                x2 = x1 + px(8.);
            }
            if x2 > x1 {
                rects.push(Rect {
                    x: x1,
                    y: top,
                    w: x2 - x1,
                    h: visible,
                });
            }
        }
        rects
    }
}

/// 构建排版。`width` 为内容区可用宽度。
#[allow(clippy::too_many_arguments)]
pub fn build_layout(
    window: &Window,
    text: &str,
    styles: &[StyleSpan],
    width: Pixels,
    family: SharedString,
    colors: &LayoutColors,
    images: &mut ImageResolver<'_>,
) -> EditorLayout {
    let ts = window.text_system();
    let font_size = px(FONT_SIZE);
    let line_height = px(LINE_HEIGHT);
    let width = width.max(px(80.));

    let mut rows: Vec<Row> = Vec::new();
    let mut y = px(0.);
    let mut line_index = 0usize;
    let mut cursor = 0usize;

    loop {
        let (line_end, next) = match text[cursor..].find('\n') {
            Some(offset) => (cursor + offset, Some(cursor + offset + 1)),
            None => (text.len(), None),
        };
        let line = &text[cursor..line_end];

        if let Some((alt, target)) = richtext::parse_image_line(line) {
            let path = images.path_of(&target);
            let exists = path.exists();
            let dims = if exists { images.dims_of(&target) } else { None };
            if exists {
                let content_w = f32::from(width);
                // 最大高度随窗口高度等比变化，窗口越大图片显示得越大。
                let viewport_h = f32::from(window.viewport_size().height);
                let height_factor = (viewport_h / REFERENCE_WINDOW_H).clamp(0.75, 3.);
                let max_image_h = max_image_height() * height_factor;
                let (disp_w, disp_h, left) = match dims {
                    Some((w, h)) if w > 0 && h > 0 => {
                        fit_image(w as f32, h as f32, content_w, max_image_h)
                    }
                    _ => {
                        let h = (content_w * 0.62).min(max_image_h);
                        (content_w, h, 0.)
                    }
                };
                let caption = if alt.is_empty() { 0. } else { IMAGE_CAPTION };
                let height = px(disp_h + caption + IMAGE_GAP);
                rows.push(Row {
                    y,
                    height,
                    kind: RowKind::Image {
                        target: target.clone(),
                        alt: alt.clone(),
                        width: disp_w,
                        height: disp_h,
                        left,
                        missing: false,
                    },
                    indent: px(0.),
                    range: cursor..line_end,
                    shaped: None,
                    line_height,
                });
                y += height;
            } else {
                let message = "图片不存在或已被移动";
                let runs = vec![make_run(
                    message.len(),
                    &family,
                    None,
                    colors.muted,
                    false,
                    false,
                    colors,
                )];
                let shaped = ts.shape_line(message.into(), font_size, &runs, None);
                let height = px(40.);
                rows.push(Row {
                    y,
                    height,
                    kind: RowKind::Image {
                        target: target.clone(),
                        alt,
                        width: 0.,
                        height: 0.,
                        left: 0.,
                        missing: true,
                    },
                    indent: px(0.),
                    range: cursor..line_end,
                    shaped: Some(shaped),
                    line_height,
                });
                y += height;
            }
            cursor = match next {
                Some(next) => next,
                None => break,
            };
            line_index += 1;
            continue;
        }

        // 块级前缀。
        let mut kind = RowKind::Text;
        let mut indent = px(0.);
        let mut content_start = cursor;
        let mut base_color = colors.ink;
        let mut base_italic = false;
        let mut base_strike = false;

        if let Some((checked, rest)) = richtext::parse_todo_line(line) {
            content_start = line_end - rest.len();
            kind = RowKind::Todo {
                checked,
                line_index,
                first: true,
            };
            indent = px(TODO_INDENT);
            if checked {
                base_color = colors.muted;
                base_strike = true;
            }
        } else if let Some(rest) = line.strip_prefix(richtext::QUOTE) {
            content_start = line_end - rest.len();
            kind = RowKind::Quote;
            indent = px(QUOTE_INDENT);
            base_italic = true;
            // 引用文字统一用灰色，与正文形成区分。
            base_color = colors.muted;
        }

        if line.is_empty() {
            rows.push(Row {
                y,
                height: px(EMPTY_LINE_HEIGHT),
                kind,
                indent,
                range: cursor..cursor,
                shaped: None,
                line_height,
            });
            y += px(EMPTY_LINE_HEIGHT);
        } else {
            let avail = (width - indent).max(px(48.));
            let mut start = content_start;
            let mut first_row = true;
            loop {
                let sub = &text[start..line_end];
                let runs = runs_for(
                    styles,
                    start..line_end,
                    &family,
                    base_color,
                    base_italic,
                    base_strike,
                    colors,
                );
                let shaped = ts.shape_line(sub.to_string().into(), font_size, &runs, None);
                let row_kind = if first_row {
                    kind.clone()
                } else {
                    match &kind {
                        RowKind::Todo {
                            checked,
                            line_index,
                            ..
                        } => RowKind::Todo {
                            checked: *checked,
                            line_index: *line_index,
                            first: false,
                        },
                        other => other.clone(),
                    }
                };
                if shaped.width() + px(2.) <= avail || sub.chars().count() <= 1 {
                    rows.push(Row {
                        y,
                        height: line_height,
                        kind: row_kind,
                        indent,
                        range: start..line_end,
                        shaped: Some(shaped),
                        line_height,
                    });
                    y += line_height;
                    break;
                }
                // 超出宽度：在该行内找一个合适的断点。
                let mut cut = shaped.closest_index_for_x(avail);
                if cut == 0 {
                    cut = sub.chars().next().map(|ch| ch.len_utf8()).unwrap_or(sub.len());
                }
                cut = cut.min(sub.len());
                while cut > 0 && !sub.is_char_boundary(cut) {
                    cut -= 1;
                }
                if cut == 0 {
                    cut = sub.chars().next().map(|ch| ch.len_utf8()).unwrap_or(sub.len());
                }
                if let Some(space) = sub[..cut].rfind(' ') {
                    if space > 0 {
                        cut = space + 1;
                    }
                }
                let piece = &sub[..cut];
                let piece_runs = runs_for(
                    styles,
                    start..start + cut,
                    &family,
                    base_color,
                    base_italic,
                    base_strike,
                    colors,
                );
                let piece_shaped = ts.shape_line(piece.to_string().into(), font_size, &piece_runs, None);
                rows.push(Row {
                    y,
                    height: line_height,
                    kind: row_kind,
                    indent,
                    range: start..start + cut,
                    shaped: Some(piece_shaped),
                    line_height,
                });
                y += line_height;
                start += cut;
                first_row = false;
            }
        }

        cursor = match next {
            Some(next) => next,
            None => break,
        };
        line_index += 1;
    }

    let placeholder = if text.is_empty() {
        let hint = "写点什么…… 也可以直接粘贴图片。";
        let runs = vec![make_run(hint.len(), &family, None, colors.muted, false, false, colors)];
        Some(ts.shape_line(hint.into(), font_size, &runs, None))
    } else {
        None
    };

    EditorLayout {
        rows,
        total_height: y,
        width,
        placeholder,
    }
}

/// 引用竖线在单行内的绘制范围：返回 `(相对内容区顶部的 y, 高度)`。
///
/// 上下相邻的引用行属于同一个引用块，竖线在行与行之间不留空隙，连成一条
/// 完整的竖线；整块只在首行顶部、末行底部各留 2px。
fn quote_bar_bounds(rows: &[Row], index: usize) -> Option<(Pixels, Pixels)> {
    let row = rows.get(index)?;
    if !matches!(row.kind, RowKind::Quote) {
        return None;
    }
    let joined_top = index
        .checked_sub(1)
        .and_then(|prev| rows.get(prev))
        .is_some_and(|prev| matches!(prev.kind, RowKind::Quote) && prev.y + prev.height == row.y);
    let joined_bottom = rows.get(index + 1).is_some_and(|next| {
        matches!(next.kind, RowKind::Quote) && row.y + row.height == next.y
    });
    let top = row.y + if joined_top { px(0.) } else { px(2.) };
    let bottom = row.y + row.height - if joined_bottom { px(0.) } else { px(2.) };
    Some((top, (bottom - top).max(px(8.))))
}

pub struct PaintState<'a> {
    pub colors: &'a LayoutColors,
    pub selection: Option<Range<usize>>,
    pub caret: Option<usize>,
    pub text_len: usize,
}

/// 在给定画布区域内绘制整篇便签（引用竖线、选区、文字、占位提示、光标）。
pub fn paint_layout(
    layout: &EditorLayout,
    bounds: Bounds<Pixels>,
    state: &PaintState,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    let colors = state.colors;

    // 引用竖线：同一引用块内相邻行首尾相接，整块只留顶部与底部 2px 圆角余量。
    for index in 0..layout.rows.len() {
        if let Some((top, height)) = quote_bar_bounds(&layout.rows, index) {
            let bar = Bounds::new(
                point(origin.x + px(1.), origin.y + top),
                size(px(3.), height),
            );
            window.paint_quad(fill(bar, colors.accent.opacity(0.55)));
        }
    }

    // 行内文字背景（字体背景色）：必须单独绘制，GPUI 的 `paint` 只画字形与装饰线。
    for row in &layout.rows {
        if let Some(line) = &row.shaped {
            let _ = line.paint_background(
                point(origin.x + row.indent, origin.y + row.y),
                row.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    // 选区背景。
    if let Some(selection) = &state.selection {
        if selection.start < selection.end {
            for rect in layout.selection_rects(selection.clone(), state.text_len) {
                let bounds = Bounds::new(
                    point(origin.x + rect.x, origin.y + rect.y),
                    size(rect.w, rect.h),
                );
                window.paint_quad(fill(bounds, colors.selection));
            }
        }
    }

    // 文字。
    for row in &layout.rows {
        if let Some(line) = &row.shaped {
            let _ = line.paint(
                point(origin.x + row.indent, origin.y + row.y),
                row.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    // 空便签的占位提示。
    if let Some(placeholder) = &layout.placeholder {
        let row_height = layout
            .rows
            .first()
            .map(|row| row.height.max(px(LINE_HEIGHT)))
            .unwrap_or(px(LINE_HEIGHT));
        let _ = placeholder.paint(
            point(origin.x, origin.y),
            row_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    // 光标。
    if let Some(caret) = state.caret {
        let (row_index, x, y) = layout.index_to_point(caret);
        let row = match layout.rows.get(row_index) {
            Some(row) => row,
            None => return,
        };
        let visible = row.height.min(px(LINE_HEIGHT));
        let caret_height = (visible - px(4.)).max(px(8.));
        let top = y + (visible - caret_height) / 2.;
        let caret_bounds = Bounds::new(
            point(origin.x + x, origin.y + top),
            size(px(1.6), caret_height),
        );
        window.paint_quad(fill(caret_bounds, colors.caret));
    }
}

#[cfg(test)]
mod tests {
    // 注意：不要 `use super::*`，否则会把 `gpui_kit::*` 里的测试宏也带进来，遮蔽内建的 `#[test]`。
    use super::{fit_image, quote_bar_bounds, Row, RowKind, LINE_HEIGHT};
    use gpui_kit::px;

    fn row(y: f32, height: f32, kind: RowKind) -> Row {
        Row {
            y: px(y),
            height: px(height),
            kind,
            indent: px(0.),
            range: 0..0,
            shaped: None,
            line_height: px(LINE_HEIGHT),
        }
    }

    #[test]
    fn quote_bars_connect_within_a_block_and_break_between_blocks() {
        let quote = |y: f32, h: f32| row(y, h, RowKind::Quote);
        let text = |y: f32, h: f32| row(y, h, RowKind::Text);

        // 两行连续引用：首行从 2px 起画到行尾，末行从行首画到底部 2px 处。
        let rows = vec![quote(0., 25.), quote(25., 25.)];
        let (top, h) = quote_bar_bounds(&rows, 0).unwrap();
        assert_eq!((top, h), (px(2.), px(23.)));
        let (top2, h2) = quote_bar_bounds(&rows, 1).unwrap();
        assert_eq!((top2, h2), (px(25.), px(23.)));
        // 两段首尾相接（2+23 = 25，25+23 = 48），中间没有空隙。
        assert_eq!(top + h, top2);
        assert_eq!(top2 + h2, px(48.));

        // 单行引用保持上下各 2px 余量。
        let rows = vec![text(0., 25.), quote(25., 25.), text(50., 25.)];
        let (top, h) = quote_bar_bounds(&rows, 1).unwrap();
        assert_eq!((top, h), (px(27.), px(21.)));
        assert!(quote_bar_bounds(&rows, 0).is_none());
        assert!(quote_bar_bounds(&rows, 2).is_none());

        // 被普通行分隔的两段引用各自独立。
        let rows = vec![quote(0., 25.), text(25., 25.), quote(50., 25.)];
        assert_eq!(quote_bar_bounds(&rows, 0).unwrap(), (px(2.), px(21.)));
        assert_eq!(quote_bar_bounds(&rows, 2).unwrap(), (px(52.), px(21.)));
    }

    #[test]
    fn images_fill_width_center_and_grow_with_the_window() {
        // 宽图（1600×900）在 356 宽的内容区里占满宽度，高度等比。
        let (w, h, left) = fit_image(1600., 900., 356., 240.);
        assert!((w - 356.).abs() < 0.01);
        assert!((h - 200.25).abs() < 0.01);
        assert!(left.abs() < 0.01);

        // 窗口变宽、变高后，同一张图片随之变大。
        let (w2, h2, _) = fit_image(1600., 900., 756., 300.);
        assert!(w2 > w + 0.01 && h2 > h + 0.01);
        assert!((w2 - 533.33).abs() < 0.02);
        assert!((h2 - 300.).abs() < 0.01);

        // 高图受最大高度限制，水平居中（左右边距相等）。
        let (w3, h3, left3) = fit_image(500., 1000., 356., 240.);
        assert!((h3 - 240.).abs() < 0.01);
        assert!((w3 - 120.).abs() < 0.01);
        assert!((left3 - (356. - 120.) / 2.).abs() < 0.01);

        // 小图也会随窗口放大，而不是停留在原始像素。
        let (w4, h4, left4) = fit_image(64., 64., 356., 240.);
        assert!((w4 - 240.).abs() < 0.01);
        assert!((h4 - 240.).abs() < 0.01);
        assert!((left4 - (356. - 240.) / 2.).abs() < 0.01);

        // 无效尺寸不应产生 NaN。
        assert_eq!(fit_image(0., 100., 356., 240.), (0., 0., 0.));
    }
}
