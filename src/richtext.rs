//! 小纸条的富文本文档模型。
//!
//! 正文是一段**纯文本**，格式信息分成两部分保存：
//!
//! - 内联样式（加粗、斜体、下划线、删除线、文字/背景颜色、链接）以字节区间
//!   的形式保存在 `styles` 里，不占用正文文字；
//! - 块级格式直接用正文里的前缀字符表达：`☐ ` / `☑ ` 待办、`• ` 无序列表、
//!   `1. ` 有序列表、`> ` 引用（渲染时隐藏前缀、改为竖线），独占一行的
//!   `![描述](img:文件名)` 表示图片（渲染时隐藏标记、直接显示图片）。
//!
//! 因此编辑区永远只显示干净的文字与真正的排版，看不到任何 `**`、`~~` 之类的标记。
//! 这一层不依赖 GPUI，所有函数都是纯函数，方便单元测试。

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// 待办（未完成）行前缀。
pub const TODO_OPEN: &str = "☐ ";
/// 待办（已完成）行前缀。
pub const TODO_DONE: &str = "☑ ";
/// 无序列表行前缀。
pub const BULLET: &str = "• ";
/// 引用行前缀（渲染时隐藏，改为左侧竖线）。
pub const QUOTE: &str = "> ";

/// 单个文本片段的内联样式。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanStyle {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<u32>,
}

impl SpanStyle {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

/// 一段拥有统一样式的文本区间（字节偏移，半开区间）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleSpan {
    pub start: usize,
    pub end: usize,
    #[serde(flatten)]
    pub style: SpanStyle,
}

impl StyleSpan {
    pub fn new(start: usize, end: usize, style: SpanStyle) -> Self {
        Self { start, end, style }
    }
}

/// 一次文本编辑的结果：新的全文与新的选区（均为字节偏移）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub value: String,
    pub selection: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Todo,
    Bullet,
    Ordered,
    Quote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorKind {
    Text,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleFlag {
    Bold,
    Italic,
    Underline,
    Strike,
}

// ---------------------------------------------------------------------------
// 样式区间维护
// ---------------------------------------------------------------------------

fn merge_adjacent(styles: Vec<StyleSpan>) -> Vec<StyleSpan> {
    let mut out: Vec<StyleSpan> = Vec::new();
    for span in styles {
        if span.start >= span.end {
            continue;
        }
        if let Some(last) = out.last_mut() {
            if last.end == span.start && last.style == span.style {
                last.end = span.end;
                continue;
            }
        }
        out.push(span);
    }
    out
}

/// 整理样式区间：丢弃空区间、排序，并合并相邻且样式相同的区间。
pub fn normalize_styles(mut styles: Vec<StyleSpan>, text_len: usize) -> Vec<StyleSpan> {
    for span in &mut styles {
        span.start = span.start.min(text_len);
        span.end = span.end.min(text_len);
    }
    styles.retain(|span| span.start < span.end);
    styles.sort_by_key(|span| (span.start, span.end));
    merge_adjacent(styles)
}

/// 在 [`normalize_styles`] 的基础上，把落在多字节字符中间的边界收拢到字符边界上。
///
/// 样式区间来自磁盘上的数据或外部输入时可能不对齐字符，排版切片必须保证
/// 每个区间端点都是 UTF-8 字符边界，否则绘制会崩溃。
pub fn sanitize_styles(mut styles: Vec<StyleSpan>, text: &str) -> Vec<StyleSpan> {
    let len = text.len();
    for span in &mut styles {
        span.start = span.start.min(len);
        span.end = span.end.min(len);
        while span.start > 0 && !text.is_char_boundary(span.start) {
            span.start -= 1;
        }
        while span.end < len && !text.is_char_boundary(span.end) {
            span.end += 1;
        }
    }
    normalize_styles(styles, len)
}

fn style_at(styles: &[StyleSpan], pos: usize) -> SpanStyle {
    styles
        .iter()
        .find(|span| span.start <= pos && pos < span.end)
        .map(|span| span.style.clone())
        .unwrap_or_default()
}

/// 把 `range` 内每一段文字的样式交给 `f` 重新计算，区间外的样式保持不变。
fn restyle_range(
    styles: &[StyleSpan],
    range: Range<usize>,
    f: impl Fn(&SpanStyle) -> SpanStyle,
) -> Vec<StyleSpan> {
    if range.start >= range.end {
        return styles.to_vec();
    }
    let mut points = vec![range.start, range.end];
    for span in styles {
        if span.start > range.start && span.start < range.end {
            points.push(span.start);
        }
        if span.end > range.start && span.end < range.end {
            points.push(span.end);
        }
    }
    points.sort_unstable();
    points.dedup();

    let mut result: Vec<StyleSpan> = Vec::new();
    // 保留区间外的部分。
    for span in styles {
        if span.end <= range.start || span.start >= range.end {
            result.push(span.clone());
        } else {
            if span.start < range.start {
                result.push(StyleSpan::new(span.start, range.start, span.style.clone()));
            }
            if span.end > range.end {
                result.push(StyleSpan::new(range.end, span.end, span.style.clone()));
            }
        }
    }
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let next = f(&style_at(styles, start));
        if !next.is_plain() {
            result.push(StyleSpan::new(start, end, next));
        }
    }
    result.sort_by_key(|span| (span.start, span.end));
    merge_adjacent(result)
}

fn flag_value(style: &SpanStyle, flag: StyleFlag) -> bool {
    match flag {
        StyleFlag::Bold => style.bold,
        StyleFlag::Italic => style.italic,
        StyleFlag::Underline => style.underline,
        StyleFlag::Strike => style.strike,
    }
}

fn set_flag(style: &mut SpanStyle, flag: StyleFlag, value: bool) {
    match flag {
        StyleFlag::Bold => style.bold = value,
        StyleFlag::Italic => style.italic = value,
        StyleFlag::Underline => style.underline = value,
        StyleFlag::Strike => style.strike = value,
    }
}

/// 让 `range` 内是否全部带有某个内联样式；用来决定切换方向。
fn range_all_have(styles: &[StyleSpan], range: Range<usize>, pred: impl Fn(&SpanStyle) -> bool) -> bool {
    let mut cursor = range.start;
    let mut boundaries = vec![range.start, range.end];
    for span in styles {
        if span.start > range.start && span.start < range.end {
            boundaries.push(span.start);
        }
        if span.end > range.start && span.end < range.end {
            boundaries.push(span.end);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    cursor = cursor.min(range.end);
    let _ = cursor;
    boundaries.windows(2).all(|pair| {
        let (start, end) = (pair[0], pair[1]);
        start >= end || pred(&style_at(styles, start))
    })
}

/// 在选区上切换加粗 / 斜体 / 下划线 / 删除线：全部已有时取消，否则全部套用。
pub fn toggle_style(styles: &[StyleSpan], range: Range<usize>, flag: StyleFlag) -> Vec<StyleSpan> {
    if range.start >= range.end {
        return styles.to_vec();
    }
    let all = range_all_have(styles, range.clone(), |style| flag_value(style, flag));
    restyle_range(styles, range, |style| {
        let mut next = style.clone();
        set_flag(&mut next, flag, !all);
        next
    })
}

/// 强制给选区套用（或清除）某个内联样式。
pub fn set_style_flag(
    styles: &[StyleSpan],
    range: Range<usize>,
    flag: StyleFlag,
    value: bool,
) -> Vec<StyleSpan> {
    restyle_range(styles, range, |style| {
        let mut next = style.clone();
        set_flag(&mut next, flag, value);
        next
    })
}

/// 设置文字颜色或背景颜色；选区已经是同一种颜色时再次选择会取消。
pub fn set_color(styles: &[StyleSpan], range: Range<usize>, kind: ColorKind, hex: u32) -> Vec<StyleSpan> {
    if range.start >= range.end {
        return styles.to_vec();
    }
    let current = |style: &SpanStyle| match kind {
        ColorKind::Text => style.color,
        ColorKind::Background => style.background,
    };
    let all_same = range_all_have(styles, range.clone(), |style| current(style) == Some(hex));
    restyle_range(styles, range, |style| {
        let mut next = style.clone();
        let value = if all_same { None } else { Some(hex) };
        match kind {
            ColorKind::Text => next.color = value,
            ColorKind::Background => next.background = value,
        }
        next
    })
}

/// 给选区添加（或取消）链接。
pub fn set_link(styles: &[StyleSpan], range: Range<usize>, url: Option<&str>) -> Vec<StyleSpan> {
    if range.start >= range.end {
        return styles.to_vec();
    }
    let url = url.map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
    match url {
        None => restyle_range(styles, range, |style| {
            let mut next = style.clone();
            next.link = None;
            next
        }),
        Some(url) => {
            let all_same = range_all_have(styles, range.clone(), |style| {
                style.link.as_deref() == Some(url.as_str())
            });
            restyle_range(styles, range, |style| {
                let mut next = style.clone();
                next.link = if all_same { None } else { Some(url.clone()) };
                next
            })
        }
    }
}

/// 当正文发生编辑（`old` → `new`）时平移、伸缩已有的样式区间。
///
/// 覆盖整个被替换区间的样式会延续到新写入的文字上，因此「先插入占位文字再
/// 套样式、随后直接打字覆盖」的体验与真正的富文本编辑器一致。
pub fn shift_styles(styles: &[StyleSpan], old: &str, new: &str) -> Vec<StyleSpan> {
    if old == new {
        return styles.to_vec();
    }
    let old_bytes = old.as_bytes();
    let new_bytes = new.as_bytes();

    let mut prefix = 0usize;
    let limit = old_bytes.len().min(new_bytes.len());
    while prefix < limit && old_bytes[prefix] == new_bytes[prefix] {
        prefix += 1;
    }
    while prefix > 0 && !old.is_char_boundary(prefix) {
        prefix -= 1;
    }

    let mut suffix = 0usize;
    let max_suffix = old_bytes.len().min(new_bytes.len()) - prefix;
    while suffix < max_suffix
        && old_bytes[old_bytes.len() - 1 - suffix] == new_bytes[new_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0 && !old.is_char_boundary(old.len() - suffix) {
        suffix -= 1;
    }

    let old_removed = prefix..old.len() - suffix;
    let inserted_len = new.len() - prefix - suffix;
    let delta = new.len() as isize - old.len() as isize;
    let pure_insert = old_removed.is_empty() && inserted_len > 0;

    let mut out: Vec<StyleSpan> = Vec::new();
    for span in styles {
        let (start, end) = (span.start, span.end);
        if end <= old_removed.start {
            if pure_insert && end == old_removed.start {
                // 光标紧贴在样式区间末尾时继续输入：新文字沿用左边的样式，
                // 就像在加粗 / 彩色文字后面接着打字一样自然。
                out.push(StyleSpan::new(start, end + inserted_len, span.style.clone()));
            } else {
                out.push(span.clone());
            }
            continue;
        }
        if start >= old_removed.end {
            let next_start = (start as isize + delta).max(0) as usize;
            let next_end = (end as isize + delta).max(0) as usize;
            out.push(StyleSpan::new(next_start, next_end, span.style.clone()));
            continue;
        }
        // 与编辑区域相交。
        let next_start = if start <= old_removed.start { start } else { prefix };
        let next_end = if end >= old_removed.end {
            (end as isize + delta).max(0) as usize
        } else {
            prefix + inserted_len
        };
        if next_start < next_end {
            out.push(StyleSpan::new(next_start, next_end, span.style.clone()));
        }
    }
    sanitize_styles(out, new)
}

// ---------------------------------------------------------------------------
// 行 / 块级辅助
// ---------------------------------------------------------------------------

fn normalize_range(value: &str, range: Range<usize>) -> Range<usize> {
    let mut start = range.start.min(value.len());
    let mut end = range.end.min(value.len()).max(start);
    while start > 0 && !value.is_char_boundary(start) {
        start -= 1;
    }
    while end < value.len() && !value.is_char_boundary(end) {
        end += 1;
    }
    start..end
}

fn replace_range(value: &str, range: Range<usize>, replacement: &str) -> String {
    let mut out = String::with_capacity(value.len() + replacement.len());
    out.push_str(&value[..range.start]);
    out.push_str(replacement);
    out.push_str(&value[range.end..]);
    out
}

/// 列出正文里的全部待办项：`(是否已完成, 去掉前缀后的文字)`。
pub fn todo_items(text: &str) -> Vec<(bool, String)> {
    text.split('\n')
        .filter_map(|line| parse_todo_line(line))
        .map(|(checked, rest)| (checked, rest.trim().to_string()))
        .filter(|(_, item)| !item.is_empty())
        .collect()
}

/// 读取正文指定行（0 开始）对应的待办项；不是待办行时返回 `None`。
pub fn todo_at_line(text: &str, line_index: usize) -> Option<(bool, String)> {
    let line = text.split('\n').nth(line_index)?;
    let (checked, rest) = parse_todo_line(line)?;
    Some((checked, rest.trim().to_string()))
}

/// 解析待办行前缀，返回 `(是否已完成, 前缀之后的内容)`。
pub fn parse_todo_line(line: &str) -> Option<(bool, &str)> {
    if let Some(rest) = line.strip_prefix(TODO_OPEN) {
        Some((false, rest))
    } else {
        line.strip_prefix(TODO_DONE).map(|rest| (true, rest))
    }
}

/// 解析有序列表行前缀 `1. `，返回前缀长度。
fn ordered_prefix_len(line: &str) -> Option<usize> {
    let digits = line.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = &line[digits..];
    if rest.starts_with(". ") {
        Some(digits + 2)
    } else {
        None
    }
}

fn has_prefix(kind: BlockKind, line: &str) -> bool {
    match kind {
        BlockKind::Todo => parse_todo_line(line).is_some(),
        BlockKind::Bullet => line.starts_with(BULLET),
        BlockKind::Ordered => ordered_prefix_len(line).is_some(),
        BlockKind::Quote => line.starts_with(QUOTE),
    }
}

fn strip_prefix_of(kind: BlockKind, line: &str) -> String {
    match kind {
        BlockKind::Todo => parse_todo_line(line)
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_else(|| line.to_string()),
        BlockKind::Bullet => line.strip_prefix(BULLET).unwrap_or(line).to_string(),
        BlockKind::Ordered => ordered_prefix_len(line)
            .map(|len| line[len..].to_string())
            .unwrap_or_else(|| line.to_string()),
        BlockKind::Quote => line.strip_prefix(QUOTE).unwrap_or(line).to_string(),
    }
}

/// 去掉行首任意一种块级前缀，返回剩下的正文。
fn strip_any_prefix(line: &str) -> &str {
    let mut s = line;
    loop {
        if let Some((_, rest)) = parse_todo_line(s) {
            s = rest;
            continue;
        }
        if let Some(rest) = s.strip_prefix(BULLET) {
            s = rest;
            continue;
        }
        if let Some(rest) = s.strip_prefix(QUOTE) {
            s = rest;
            continue;
        }
        if let Some(len) = ordered_prefix_len(s) {
            s = &s[len..];
            continue;
        }
        break;
    }
    s
}

/// 对选区覆盖的每一行应用或取消块级前缀（待办、无序列表、有序列表、引用）。
pub fn apply_block_prefix(value: &str, range: Range<usize>, kind: BlockKind) -> Edit {
    let r = normalize_range(value, range);
    let line_start = value[..r.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = value[r.end..]
        .find('\n')
        .map(|i| r.end + i)
        .unwrap_or(value.len());
    let block = &value[line_start..line_end];
    let lines: Vec<&str> = block.split('\n').collect();

    let all_have = lines.iter().all(|line| has_prefix(kind, line));
    let new_lines: Vec<String> = if all_have {
        lines.iter().map(|line| strip_prefix_of(kind, line)).collect()
    } else {
        lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let base = strip_any_prefix(line);
                match kind {
                    BlockKind::Todo => format!("{TODO_OPEN}{base}"),
                    BlockKind::Bullet => format!("{BULLET}{base}"),
                    BlockKind::Ordered => format!("{}. {base}", index + 1),
                    BlockKind::Quote => format!("{QUOTE}{base}"),
                }
            })
            .collect()
    };

    let new_block = new_lines.join("\n");
    let new_value = replace_range(value, line_start..line_end, &new_block);
    let selection = line_start..line_start + new_block.len();
    Edit {
        value: new_value,
        selection,
    }
}

/// 补全链接：缺少协议时默认使用 https。
pub fn normalize_url(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
    {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

/// 清理图片描述：去掉会破坏 `![描述](目标)` 标记的字符，并限制长度。
pub fn sanitize_alt(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| if matches!(ch, '\n' | '\r' | '\t') { ' ' } else { ch })
        .filter(|ch| !matches!(ch, '[' | ']' | '(' | ')'))
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let alt: String = collapsed.chars().take(30).collect();
    if alt.is_empty() {
        "图片".to_string()
    } else {
        alt
    }
}

/// 在选区处插入一张独占一行的图片：`![描述](img:文件名)`。
///
/// 插入位置前后的内容会自动补上换行，保证图片标记单独成行；选区内容会被替换。
pub fn apply_image(value: &str, range: Range<usize>, alt: &str, file_name: &str) -> Edit {
    let r = normalize_range(value, range);
    let alt = sanitize_alt(alt);
    let marker = format!("![{alt}](img:{file_name})");
    let before = &value[..r.start];
    let after = &value[r.end..];

    let mut insert = String::new();
    if !before.is_empty() && !before.ends_with('\n') {
        insert.push('\n');
    }
    insert.push_str(&marker);
    // 图片标记后面总是另起一行，并把光标放到那一行行首：紧接着打字不会粘在
    // 标记末尾，图片也就不会被破坏成普通文字。
    let skip_existing_newline = after.starts_with('\n');
    if !skip_existing_newline {
        insert.push('\n');
    }

    let mut new_value = String::with_capacity(value.len() + insert.len());
    new_value.push_str(before);
    new_value.push_str(&insert);
    new_value.push_str(after);
    let cursor = r.start
        + insert.len()
        + if skip_existing_newline { 1 } else { 0 };
    Edit {
        value: new_value,
        selection: cursor..cursor,
    }
}

/// 在列表 / 待办 / 引用行按回车之后，为新的一行自动补上同类块级前缀。
///
/// `cursor` 是输入引擎刚插入换行后的光标位置（位于新行行首，字节偏移）。
/// - 有序列表：序号 + 1（`1. ` → `2. `）；
/// - 无序列表 / 复选框 / 引用：补上同样的前缀（新的复选框总是未勾选）；
/// - 当前项只有前缀、没有内容时再回车：退出该块（去掉前缀和刚才的换行）。
///
/// 返回新的全文与光标位置；当前行不是这些块级元素时返回 `None`。
pub fn continue_block_on_newline(value: &str, cursor: usize) -> Option<Edit> {
    let cursor = cursor.min(value.len());
    if cursor == 0 || !value.is_char_boundary(cursor) {
        return None;
    }
    if value.as_bytes().get(cursor - 1) != Some(&b'\n') {
        return None;
    }
    let line_start = value[..cursor - 1].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &value[line_start..cursor - 1];

    let (next_prefix, rest): (String, &str) = if let Some((_, rest)) = parse_todo_line(line) {
        (TODO_OPEN.to_string(), rest)
    } else if let Some(rest) = line.strip_prefix(BULLET) {
        (BULLET.to_string(), rest)
    } else if let Some(prefix_len) = ordered_prefix_len(line) {
        let number = line[..prefix_len - 2].parse::<u64>().unwrap_or(1);
        (format!("{}. ", number.saturating_add(1)), &line[prefix_len..])
    } else if let Some(rest) = line.strip_prefix(QUOTE) {
        (QUOTE.to_string(), rest)
    } else {
        return None;
    };

    if rest.trim().is_empty() {
        // 空列表项 / 空引用再回车：退出该块，去掉前缀和刚才多出来的换行。
        let mut new_value = String::with_capacity(value.len());
        new_value.push_str(&value[..line_start]);
        new_value.push_str(&value[cursor..]);
        return Some(Edit {
            value: new_value,
            selection: line_start..line_start,
        });
    }

    let mut new_value = String::with_capacity(value.len() + next_prefix.len());
    new_value.push_str(&value[..cursor]);
    new_value.push_str(&next_prefix);
    new_value.push_str(&value[cursor..]);
    let caret = cursor + next_prefix.len();
    Some(Edit {
        value: new_value,
        selection: caret..caret,
    })
}

/// 切换指定行上的待办复选框状态。
pub fn toggle_todo_at_line(value: &str, line_index: usize) -> Option<String> {
    let lines: Vec<&str> = value.split('\n').collect();
    let line = *lines.get(line_index)?;
    let (checked, rest) = parse_todo_line(line)?;
    let replacement = if checked {
        format!("{TODO_OPEN}{rest}")
    } else {
        format!("{TODO_DONE}{rest}")
    };
    let mut out = String::with_capacity(value.len() + 2);
    for (index, current) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if index == line_index {
            out.push_str(&replacement);
        } else {
            out.push_str(current);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// 查询
// ---------------------------------------------------------------------------

/// 解析独占一行的图片标记：`![描述](目标)`。行内夹带其他文字时返回 `None`。
pub fn parse_image_line(line: &str) -> Option<(String, String)> {
    let s = line.trim();
    let rest = s.strip_prefix("![")?;
    let close = rest.find("](")?;
    let alt = rest[..close].trim();
    let after = &rest[close + 2..];
    let target = after.strip_suffix(')')?.trim();
    if target.is_empty() || target.contains('\n') || target.contains(')') {
        return None;
    }
    Some((alt.to_string(), target.to_string()))
}

/// 去掉图片标记、引用前缀后的可读文本，用于卡片摘要与字数统计。
pub fn plain_text(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if parse_image_line(line).is_some() {
            continue;
        }
        lines.push(line.strip_prefix(QUOTE).unwrap_or(line));
    }
    lines.join("\n")
}

/// 正文中包含的图片块数量。
pub fn image_count(text: &str) -> usize {
    text.split('\n')
        .filter(|line| parse_image_line(line).is_some())
        .count()
}

// ---------------------------------------------------------------------------
// 旧版标记语法迁移（v1 → v2）
// ---------------------------------------------------------------------------

fn push_styled(raw: &mut Vec<StyleSpan>, start: usize, style: &SpanStyle) -> usize {
    raw.push(StyleSpan::new(start, 0, style.clone()));
    raw.len() - 1
}

fn parse_legacy_inline(s: &str, style: &SpanStyle, out: &mut String, raw: &mut Vec<StyleSpan>) {
    let mut plain = String::new();
    let mut i = 0usize;

    let flush = |plain: &mut String, out: &mut String| {
        if !plain.is_empty() {
            out.push_str(plain);
            plain.clear();
        }
    };

    while i < s.len() {
        let rest = &s[i..];

        if rest.starts_with("**") {
            if let Some(end) = rest[2..].find("**") {
                if end > 0 {
                    flush(&mut plain, out);
                    let mut next = style.clone();
                    next.bold = true;
                    let start = out.len();
                    let idx = push_styled(raw, start, &next);
                    parse_legacy_inline(&rest[2..2 + end], &next, out, raw);
                    raw[idx].end = out.len();
                    i += 2 + end + 2;
                    continue;
                }
            }
        }
        if rest.starts_with("~~") {
            if let Some(end) = rest[2..].find("~~") {
                if end > 0 {
                    flush(&mut plain, out);
                    let mut next = style.clone();
                    next.strike = true;
                    let start = out.len();
                    let idx = push_styled(raw, start, &next);
                    parse_legacy_inline(&rest[2..2 + end], &next, out, raw);
                    raw[idx].end = out.len();
                    i += 2 + end + 2;
                    continue;
                }
            }
        }
        if rest.starts_with('*') && !rest.starts_with("**") {
            if let Some(end) = rest[1..].find('*') {
                if end > 0 {
                    flush(&mut plain, out);
                    let mut next = style.clone();
                    next.italic = true;
                    let start = out.len();
                    let idx = push_styled(raw, start, &next);
                    parse_legacy_inline(&rest[1..1 + end], &next, out, raw);
                    raw[idx].end = out.len();
                    i += 1 + end + 1;
                    continue;
                }
            }
        }
        if rest.starts_with("<u>") {
            if let Some(close) = rest[3..].find("</u>") {
                flush(&mut plain, out);
                let mut next = style.clone();
                next.underline = true;
                let start = out.len();
                let idx = push_styled(raw, start, &next);
                parse_legacy_inline(&rest[3..3 + close], &next, out, raw);
                raw[idx].end = out.len();
                i += 3 + close + 4;
                continue;
            }
        }
        if rest.starts_with("<c:#") || rest.starts_with("<bg:#") {
            let is_bg = rest.starts_with("<bg:#");
            let open_len = if is_bg { 5 } else { 4 };
            let close_tag = if is_bg { "</bg>" } else { "</c>" };
            if let Some(gt) = rest.find('>') {
                let hex = &rest[open_len..gt];
                if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    if let Some(close) = rest[gt + 1..].find(close_tag) {
                        if close > 0 {
                            if let Ok(color) = u32::from_str_radix(hex, 16) {
                                flush(&mut plain, out);
                                let mut next = style.clone();
                                if is_bg {
                                    next.background = Some(color);
                                } else {
                                    next.color = Some(color);
                                }
                                let start = out.len();
                                let idx = push_styled(raw, start, &next);
                                parse_legacy_inline(&rest[gt + 1..gt + 1 + close], &next, out, raw);
                                raw[idx].end = out.len();
                                i += gt + 1 + close + close_tag.len();
                                continue;
                            }
                        }
                    }
                }
            }
        }
        if rest.starts_with('[') {
            if let Some(mid) = rest.find("](") {
                if mid > 1 {
                    let after = mid + 2;
                    if let Some(rel) = rest[after..].find(')') {
                        if rel > 0 {
                            let label = &rest[1..mid];
                            let url = rest[after..after + rel].trim();
                            if !url.is_empty() {
                                flush(&mut plain, out);
                                let mut next = style.clone();
                                next.link = Some(url.to_string());
                                let start = out.len();
                                let idx = push_styled(raw, start, &next);
                                parse_legacy_inline(label, &next, out, raw);
                                raw[idx].end = out.len();
                                i += after + rel + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }

        let ch = rest.chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut plain, out);
}

fn legacy_todo(line: &str) -> Option<(bool, &str)> {
    for (prefix, checked) in [
        ("- [ ] ", false),
        ("- [x] ", true),
        ("- [X] ", true),
        ("- [] ", false),
        ("- []", false),
        ("- [ ]", false),
        ("- [x]", true),
        ("- [X]", true),
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            return Some((checked, rest));
        }
    }
    None
}

fn compose(outer: &SpanStyle, inner: &SpanStyle) -> SpanStyle {
    SpanStyle {
        bold: outer.bold || inner.bold,
        italic: outer.italic || inner.italic,
        underline: outer.underline || inner.underline,
        strike: outer.strike || inner.strike,
        link: inner.link.clone().or_else(|| outer.link.clone()),
        color: inner.color.or(outer.color),
        background: inner.background.or(outer.background),
    }
}

/// 把可能重叠的样式区间（来自嵌套标记）拆成互不重叠的区间。
fn flatten_styles(raw: &[StyleSpan], text_len: usize) -> Vec<StyleSpan> {
    let mut points: Vec<usize> = Vec::new();
    for span in raw {
        let start = span.start.min(text_len);
        let end = span.end.min(text_len);
        if start < end {
            points.push(start);
            points.push(end);
        }
    }
    points.sort_unstable();
    points.dedup();
    let mut out: Vec<StyleSpan> = Vec::new();
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let mut style = SpanStyle::default();
        let mut any = false;
        for span in raw {
            if span.start <= start && span.end >= end {
                style = compose(&style, &span.style);
                any = true;
            }
        }
        if any && !style.is_plain() {
            out.push(StyleSpan::new(start, end, style));
        }
    }
    normalize_styles(out, text_len)
}

/// 把 v1 的标记语法（`**加粗**`、`- [ ] 待办` 等）转换成新的纯文本 + 样式区间。
///
/// 只在首次升级旧数据与生成示例便签时使用；之后正文里不再出现任何标记符号。
pub fn parse_legacy(markdown: &str) -> (String, Vec<StyleSpan>) {
    let mut out = String::new();
    let mut raw: Vec<StyleSpan> = Vec::new();
    let base = SpanStyle::default();

    for (index, line) in markdown.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let trimmed = line.trim();
        if parse_image_line(trimmed).is_some() {
            out.push_str(trimmed);
            continue;
        }
        let s = line.trim();
        if let Some((checked, rest)) = legacy_todo(s) {
            out.push_str(if checked { TODO_DONE } else { TODO_OPEN });
            parse_legacy_inline(rest, &base, &mut out, &mut raw);
            continue;
        }
        if let Some(rest) = s.strip_prefix("- ") {
            out.push_str(BULLET);
            parse_legacy_inline(rest, &base, &mut out, &mut raw);
            continue;
        }
        if let Some(rest) = s.strip_prefix("> ") {
            out.push_str(QUOTE);
            parse_legacy_inline(rest, &base, &mut out, &mut raw);
            continue;
        }
        if s == ">" {
            out.push_str(QUOTE);
            continue;
        }
        if let Some(prefix_len) = ordered_prefix_len(s) {
            out.push_str(&s[..prefix_len]);
            parse_legacy_inline(&s[prefix_len..], &base, &mut out, &mut raw);
            continue;
        }
        parse_legacy_inline(s, &base, &mut out, &mut raw);
    }

    let styles = flatten_styles(&raw, out.len());
    (out, styles)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span_text<'a, 'b>(text: &'a str, styles: &'b [StyleSpan]) -> Vec<(&'a str, &'b SpanStyle)> {
        styles
            .iter()
            .map(|span| (&text[span.start..span.end], &span.style))
            .collect()
    }

    #[test]
    fn toggle_bold_and_merge() {
        let text = "写点重点";
        let styles = toggle_style(&[], 6..12, StyleFlag::Bold);
        assert_eq!(span_text(text, &styles), vec![("重点", &SpanStyle { bold: true, ..Default::default() })]);
        // 再次切换取消。
        let undone = toggle_style(&styles, 6..12, StyleFlag::Bold);
        assert!(undone.is_empty());
    }

    #[test]
    fn styles_partial_and_keep_other_flags() {
        let text = "hello world";
        let bold = toggle_style(&[], 0..5, StyleFlag::Bold);
        let both = toggle_style(&bold, 0..5, StyleFlag::Italic);
        assert_eq!(
            both,
            vec![StyleSpan::new(0, 5, SpanStyle { bold: true, italic: true, ..Default::default() })]
        );
        let italic_only = toggle_style(&both, 0..5, StyleFlag::Bold);
        assert_eq!(
            italic_only,
            vec![StyleSpan::new(0, 5, SpanStyle { italic: true, ..Default::default() })]
        );
        // 部分覆盖：只给后半段加粗。
        let partial = toggle_style(&[], 6..11, StyleFlag::Bold);
        assert_eq!(span_text(text, &partial), vec![("world", &SpanStyle { bold: true, ..Default::default() })]);
    }

    #[test]
    fn colors_and_links_toggle() {
        let red = set_color(&[], 0..6, ColorKind::Text, 0xD9483B);
        assert_eq!(red[0].style.color, Some(0xD9483B));
        let back = set_color(&red, 0..6, ColorKind::Text, 0xD9483B);
        assert!(back.is_empty());

        let bg = set_color(&[], 0..6, ColorKind::Background, 0xFFF3B0);
        assert_eq!(bg[0].style.background, Some(0xFFF3B0));

        let linked = set_link(&[], 0..6, Some("gpui.rs"));
        assert_eq!(linked[0].style.link.as_deref(), Some("gpui.rs"));
        let combined = set_color(&linked, 0..6, ColorKind::Text, 0x123456);
        assert_eq!(combined[0].style.link.as_deref(), Some("gpui.rs"));
        assert_eq!(combined[0].style.color, Some(0x123456));
    }

    #[test]
    fn shift_styles_keeps_style_when_overwriting_placeholder() {
        // 选中「加粗文字」后直接打字覆盖：样式保留在新输入的文字上。
        let old = "前加粗文字后";
        let styles = vec![StyleSpan::new(3, 15, SpanStyle { bold: true, ..Default::default() })];
        let new = "前你好后";
        let shifted = shift_styles(&styles, old, new);
        assert_eq!(
            shifted,
            vec![StyleSpan::new(3, 9, SpanStyle { bold: true, ..Default::default() })]
        );
    }

    #[test]
    fn shift_styles_handles_typing_deleting_and_after() {
        let old = "hello";
        let styles = vec![StyleSpan::new(0, 5, SpanStyle { italic: true, ..Default::default() })];
        // 中间插入。
        let inserted = shift_styles(&styles, old, "helXlo");
        assert_eq!(inserted, vec![StyleSpan::new(0, 6, SpanStyle { italic: true, ..Default::default() })]);
        // 删除中间字符。
        let deleted = shift_styles(&styles, old, "helo");
        assert_eq!(deleted, vec![StyleSpan::new(0, 4, SpanStyle { italic: true, ..Default::default() })]);
        // 在样式末尾继续输入：新文字延续这段样式。
        let after = shift_styles(&styles, old, "hello!!");
        assert_eq!(after, vec![StyleSpan::new(0, 7, SpanStyle { italic: true, ..Default::default() })]);
        // 在样式之前输入：样式只跟着原来的文字后移。
        let before = shift_styles(&styles, old, "!!hello");
        assert_eq!(before, vec![StyleSpan::new(2, 7, SpanStyle { italic: true, ..Default::default() })]);
        // 前一段样式结束后再输入，不会跳到光标所在位置去套样式。
        let two_runs = vec![
            StyleSpan::new(0, 2, SpanStyle { bold: true, ..Default::default() }),
            StyleSpan::new(3, 5, SpanStyle { italic: true, ..Default::default() }),
        ];
        let between = shift_styles(&two_runs, "ab-cd", "abX-cd");
        assert_eq!(between[0], StyleSpan::new(0, 3, SpanStyle { bold: true, ..Default::default() }));
        assert_eq!(between[1], StyleSpan::new(4, 6, SpanStyle { italic: true, ..Default::default() }));
        // 删除整个样式区间后不残留空区间。
        let removed = shift_styles(&styles, old, "");
        assert!(removed.is_empty());
    }

    #[test]
    fn block_prefixes_toggle_on_plain_text() {
        let value = "第一行\n第二行";
        let todo = apply_block_prefix(value, 0..value.len(), BlockKind::Todo);
        assert_eq!(todo.value, "☐ 第一行\n☐ 第二行");

        let ordered = apply_block_prefix(&todo.value, todo.selection.clone(), BlockKind::Ordered);
        assert_eq!(ordered.value, "1. 第一行\n2. 第二行");

        let quote = apply_block_prefix(&ordered.value, ordered.selection.clone(), BlockKind::Quote);
        assert_eq!(quote.value, "> 第一行\n> 第二行");

        let bullet = apply_block_prefix(&quote.value, quote.selection.clone(), BlockKind::Bullet);
        assert_eq!(bullet.value, "• 第一行\n• 第二行");

        let plain = apply_block_prefix(&bullet.value, bullet.selection.clone(), BlockKind::Bullet);
        assert_eq!(plain.value, "第一行\n第二行");
    }

    #[test]
    fn block_prefix_only_touches_selected_lines() {
        let value = "第一行\n第二行\n第三行";
        let start = value.find("第二行").unwrap();
        let edit = apply_block_prefix(value, start..start + 3, BlockKind::Bullet);
        assert_eq!(edit.value, "第一行\n• 第二行\n第三行");
    }

    #[test]
    fn todo_line_toggles() {
        let value = "标题\n☐ 买牛奶\n☑ 写周报";
        let toggled = toggle_todo_at_line(value, 1).unwrap();
        assert_eq!(toggled, "标题\n☑ 买牛奶\n☑ 写周报");
        let toggled_back = toggle_todo_at_line(&toggled, 2).unwrap();
        assert_eq!(toggled_back, "标题\n☑ 买牛奶\n☐ 写周报");
        assert!(toggle_todo_at_line(value, 0).is_none());
    }

    #[test]
    fn todo_items_and_lookup_by_line() {
        let value = "标题\n☐ 买牛奶\n普通行\n☑ 写周报\n☐   ";
        let items = todo_items(value);
        assert_eq!(
            items,
            vec![
                (false, "买牛奶".to_string()),
                (true, "写周报".to_string()),
            ]
        );
        assert_eq!(todo_at_line(value, 1), Some((false, "买牛奶".to_string())));
        assert_eq!(todo_at_line(value, 3), Some((true, "写周报".to_string())));
        assert_eq!(todo_at_line(value, 0), None);
        assert_eq!(todo_at_line(value, 2), None);
        assert_eq!(todo_at_line(value, 99), None);
    }

    #[test]
    fn newline_continues_lists_checkboxes_and_quotes() {
        // 无序列表。
        let source = "• 第一项\n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "• 第一项\n• ");
        assert_eq!(edit.selection, edit.value.len()..edit.value.len());

        // 有序列表序号 + 1。
        let edit = continue_block_on_newline("1. 第一项\n", "1. 第一项\n".len()).unwrap();
        assert_eq!(edit.value, "1. 第一项\n2. ");
        let edit = continue_block_on_newline("9. 第九项\n", "9. 第九项\n".len()).unwrap();
        assert_eq!(edit.value, "9. 第九项\n10. ");

        // 复选框：新项总是未勾选。
        let source = "☑ 已完成\n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "☑ 已完成\n☐ ");

        // 引用。
        let source = "> 引用内容\n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "> 引用内容\n> ");

        // 在行中间回车：后半段成为新项的内容。
        let cursor = "• 第一项\n".len();
        let edit = continue_block_on_newline("• 第一项\n第二段", cursor).unwrap();
        assert_eq!(edit.value, "• 第一项\n• 第二段");
        assert_eq!(edit.selection, "• 第一项\n• ".len().."• 第一项\n• ".len());

        // 普通行不处理。
        let source = "普通文字\n";
        assert!(continue_block_on_newline(source, source.len()).is_none());
        let source = "• 没有换行";
        assert!(continue_block_on_newline(source, source.len()).is_none());
    }

    #[test]
    fn newline_on_empty_item_exits_block() {
        let source = "• 第一项\n• \n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "• 第一项\n");
        assert_eq!(edit.selection, edit.value.len()..edit.value.len());

        let source = "1. 项\n2. \n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "1. 项\n");

        let source = "> 引用\n> \n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "> 引用\n");

        let source = "☐ 任务\n☐ \n";
        let edit = continue_block_on_newline(source, source.len()).unwrap();
        assert_eq!(edit.value, "☐ 任务\n");
    }

    #[test]
    fn links_are_normalized() {
        assert_eq!(normalize_url("gpui.rs"), "https://gpui.rs");
        assert_eq!(normalize_url("https://gpui.rs"), "https://gpui.rs");
        assert_eq!(normalize_url("mailto:a@b.com"), "mailto:a@b.com");
    }

    #[test]
    fn image_blocks_are_hidden_from_plain_text() {
        let text = "![海边日落](img:海边-1a2b3c4d.png)\n\n今天的记录";
        assert_eq!(plain_text(text), "\n今天的记录");
        assert_eq!(image_count(text), 1);
        assert_eq!(image_count("没有图片 ![猫](img:a.png) 在行内"), 0);
        assert_eq!(image_count("![猫](img:a.png) 后面还有字"), 0);
        assert_eq!(
            parse_image_line("![海边日落](img:海边-1a2b3c4d.png)"),
            Some(("海边日落".to_string(), "img:海边-1a2b3c4d.png".to_string()))
        );
    }

    #[test]
    fn apply_image_places_marker_on_its_own_line() {
        let empty = apply_image("", 0..0, "风景", "风景-aa.png");
        assert_eq!(empty.value, "![风景](img:风景-aa.png)\n");
        assert_eq!(empty.selection, empty.value.len()..empty.value.len());

        let tail = apply_image("第一行", 9..9, "风景", "f.png");
        assert_eq!(tail.value, "第一行\n![风景](img:f.png)\n");
        assert_eq!(tail.selection, tail.value.len()..tail.value.len());

        let start = "第一行\n第二行".find("第二行").unwrap();
        let middle = apply_image("第一行\n第二行", start..start, "风景", "f.png");
        assert_eq!(middle.value, "第一行\n![风景](img:f.png)\n第二行");
        assert_eq!(middle.selection.start, middle.value.find("第二行").unwrap());

        let replaced = apply_image("旧的图\n保留", 0..9, "风景", "f.png");
        assert_eq!(replaced.value, "![风景](img:f.png)\n保留");
        assert_eq!(replaced.selection.start, replaced.value.find("保留").unwrap());
    }

    #[test]
    fn image_alt_is_sanitized() {
        assert_eq!(sanitize_alt("  a[b](c)\nd  "), "abc d");
        assert_eq!(sanitize_alt("   "), "图片");
        let long = "很长的描述".repeat(20);
        assert!(sanitize_alt(&long).chars().count() <= 30);

        let edit = apply_image("", 0..0, "a]b(c)", "x.png");
        let blocks = parse_image_line(&edit.value);
        assert!(blocks.is_some());
    }

    #[test]
    fn legacy_markup_converts_to_plain_text_with_styles() {
        let markdown = "**欢迎** —— 试试 *斜体*、<u>下划线</u>、~~删除~~、<c:#D9534F>彩色</c> 和 <bg:#FFF3B0>荧光</bg>。\n\n\
                        - [ ] 待办\n- [x] 完成\n- 列表项\n\n1. 第一\n2. 第二\n\n> 引用\n\n看 [GPUI](https://gpui.rs)";
        let (text, styles) = parse_legacy(markdown);
        assert_eq!(
            text,
            "欢迎 —— 试试 斜体、下划线、删除、彩色 和 荧光。\n\n☐ 待办\n☑ 完成\n• 列表项\n\n1. 第一\n2. 第二\n\n> 引用\n\n看 GPUI"
        );
        assert!(!text.contains("**") && !text.contains("<u>") && !text.contains("~~"));
        let find_style = |needle: &str| -> SpanStyle {
            let start = text.find(needle).unwrap();
            styles
                .iter()
                .find(|span| span.start <= start && start < span.end)
                .map(|span| span.style.clone())
                .unwrap_or_default()
        };
        assert!(find_style("欢迎").bold);
        assert!(find_style("斜体").italic);
        assert!(find_style("下划线").underline);
        assert!(find_style("删除").strike);
        assert_eq!(find_style("彩色").color, Some(0xD9534F));
        assert_eq!(find_style("荧光").background, Some(0xFFF3B0));
        assert_eq!(find_style("GPUI").link.as_deref(), Some("https://gpui.rs"));
        assert!(find_style("试试").is_plain());
        // 样式区间互不重叠且按序排列。
        for pair in styles.windows(2) {
            assert!(pair[0].end <= pair[1].start);
        }
    }

    #[test]
    fn legacy_nested_markup_composes_styles() {
        let markdown = "**加粗里的 *斜体* 和 <u>下划线</u>**";
        let (text, styles) = parse_legacy(markdown);
        assert_eq!(text, "加粗里的 斜体 和 下划线");
        let italic_style = styles
            .iter()
            .find(|span| span.start == text.find("斜体").unwrap())
            .unwrap();
        assert!(italic_style.style.bold && italic_style.style.italic);
        let underline_style = styles
            .iter()
            .find(|span| span.start == text.find("下划线").unwrap())
            .unwrap();
        assert!(underline_style.style.bold && underline_style.style.underline);
    }

    #[test]
    fn legacy_migration_is_stable_for_plain_text() {
        let plain = "一段普通文字\n\n☐ 待办\n> 引用";
        let (text, styles) = parse_legacy(plain);
        assert_eq!(text, "一段普通文字\n\n☐ 待办\n> 引用");
        assert!(styles.is_empty());
    }

    #[test]
    fn sanitize_snaps_misaligned_boundaries_to_char_edges() {
        let text = "中文ABC";
        // 「中」占 0..3，「文」占 3..6：故意给一个落在字符中间的区间。
        let raw = vec![StyleSpan::new(1, 5, SpanStyle { bold: true, ..Default::default() })];
        let fixed = sanitize_styles(raw, text);
        assert_eq!(fixed.len(), 1);
        assert_eq!((fixed[0].start, fixed[0].end), (0, 6));
        assert_eq!(&text[fixed[0].start..fixed[0].end], "中文");
    }
}
