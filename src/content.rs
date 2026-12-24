//! 便签正文的二进制编码。
//!
//! 数据库里每条便签的 `content` 列是一个 BLOB，这里定义了它的格式：
//! 正文（UTF-8 文本）+ 内联样式区间被打包成一段紧凑的二进制，不依赖 JSON，
//! 也不怕正文里出现任意字符。格式带魔数与版本号，以后升级格式时可以在
//! `decode` 里按版本兼容读取。
//!
//! 布局（整数均为小端）：
//!
//! ```text
//! "QJNT" | u8 版本(=1) | u32 正文字节数 | 正文 UTF-8
//!        | u32 样式数    | 每个样式: u32 start | u32 end | u8 标志位
//!                         [u32 文字色] [u32 背景色] [u32 长度 + 链接 UTF-8]
//! ```
//!
//! 标志位：bit0 加粗、bit1 斜体、bit2 下划线、bit3 删除线、bit4 有文字色、
//! bit5 有背景色、bit6 有链接。

use crate::richtext::{SpanStyle, StyleSpan};

const MAGIC: &[u8; 4] = b"QJNT";
const FORMAT_VERSION: u8 = 1;

const FLAG_BOLD: u8 = 1 << 0;
const FLAG_ITALIC: u8 = 1 << 1;
const FLAG_UNDERLINE: u8 = 1 << 2;
const FLAG_STRIKE: u8 = 1 << 3;
const FLAG_COLOR: u8 = 1 << 4;
const FLAG_BACKGROUND: u8 = 1 << 5;
const FLAG_LINK: u8 = 1 << 6;

/// 把正文与样式区间编码为二进制。
pub fn encode(body: &str, styles: &[StyleSpan]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + body.len() + styles.len() * 9);
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_VERSION);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(&(styles.len() as u32).to_le_bytes());

    for span in styles {
        let style = &span.style;
        out.extend_from_slice(&(span.start as u32).to_le_bytes());
        out.extend_from_slice(&(span.end as u32).to_le_bytes());
        let mut flags = 0u8;
        if style.bold {
            flags |= FLAG_BOLD;
        }
        if style.italic {
            flags |= FLAG_ITALIC;
        }
        if style.underline {
            flags |= FLAG_UNDERLINE;
        }
        if style.strike {
            flags |= FLAG_STRIKE;
        }
        if style.color.is_some() {
            flags |= FLAG_COLOR;
        }
        if style.background.is_some() {
            flags |= FLAG_BACKGROUND;
        }
        if style.link.is_some() {
            flags |= FLAG_LINK;
        }
        out.push(flags);
        if let Some(color) = style.color {
            out.extend_from_slice(&color.to_le_bytes());
        }
        if let Some(background) = style.background {
            out.extend_from_slice(&background.to_le_bytes());
        }
        if let Some(link) = &style.link {
            out.extend_from_slice(&(link.len() as u32).to_le_bytes());
            out.extend_from_slice(link.as_bytes());
        }
    }
    out
}

/// 从二进制解码正文与样式区间。
///
/// 返回 `None` 表示数据不是本格式（或已损坏）：调用方可以把它当作纯文本
/// 或丢弃，而不是让应用崩溃。
pub fn decode(bytes: &[u8]) -> Option<(String, Vec<StyleSpan>)> {
    let mut cursor = Cursor::new(bytes);
    if cursor.take(4)? != MAGIC {
        return None;
    }
    let version = cursor.u8()?;
    if version != FORMAT_VERSION {
        return None;
    }

    let body_len = cursor.u32()? as usize;
    let body = std::str::from_utf8(cursor.take(body_len)?).ok()?.to_string();
    if !body.is_char_boundary(body.len()) {
        return None;
    }

    let count = cursor.u32()? as usize;
    let mut styles = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let start = cursor.u32()? as usize;
        let end = cursor.u32()? as usize;
        let flags = cursor.u8()?;
        let color = if flags & FLAG_COLOR != 0 {
            Some(cursor.u32()?)
        } else {
            None
        };
        let background = if flags & FLAG_BACKGROUND != 0 {
            Some(cursor.u32()?)
        } else {
            None
        };
        let link = if flags & FLAG_LINK != 0 {
            let len = cursor.u32()? as usize;
            Some(std::str::from_utf8(cursor.take(len)?).ok()?.to_string())
        } else {
            None
        };
        styles.push(StyleSpan {
            start,
            end,
            style: SpanStyle {
                bold: flags & FLAG_BOLD != 0,
                italic: flags & FLAG_ITALIC != 0,
                underline: flags & FLAG_UNDERLINE != 0,
                strike: flags & FLAG_STRIKE != 0,
                link,
                color,
                background,
            },
        });
    }

    Some((body, styles))
}

/// 把数据库里的 BLOB 读成正文与样式：优先按二进制格式解析；如果不是本格式
/// 但仍是合法的 UTF-8（例如手工写入了纯文本），就当作没有样式的纯文本。
pub fn decode_or_text(bytes: &[u8]) -> (String, Vec<StyleSpan>) {
    match decode(bytes) {
        Some(decoded) => decoded,
        None => match std::str::from_utf8(bytes) {
            Ok(text) => (text.to_string(), Vec::new()),
            Err(_) => (String::new(), Vec::new()),
        },
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        if end > self.bytes.len() {
            return None;
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.take(4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rich() -> (String, Vec<StyleSpan>) {
        let body = "第一行\n☐ 待办 **不是标记**\n> 引用".to_string();
        let styles = vec![
            StyleSpan::new(
                0,
                "第一行".len(),
                SpanStyle {
                    bold: true,
                    italic: true,
                    underline: true,
                    strike: true,
                    color: Some(0xD9534F),
                    background: Some(0xFFF3B0),
                    link: Some("https://gpui.rs/文档".to_string()),
                },
            ),
            StyleSpan::new(
                body.find("待办").unwrap(),
                body.find("待办").unwrap() + "待办".len(),
                SpanStyle {
                    color: Some(0x3B7DD8),
                    ..Default::default()
                },
            ),
        ];
        (body, styles)
    }

    #[test]
    fn roundtrip_preserves_body_and_all_style_fields() {
        let (body, styles) = rich();
        let bytes = encode(&body, &styles);
        assert!(bytes.starts_with(MAGIC));
        let (decoded_body, decoded_styles) = decode(&bytes).expect("能解码");
        assert_eq!(decoded_body, body);
        assert_eq!(decoded_styles, styles);
    }

    #[test]
    fn empty_note_roundtrips() {
        let bytes = encode("", &[]);
        assert_eq!(decode(&bytes), Some((String::new(), Vec::new())));
    }

    #[test]
    fn plain_text_fallback_still_loads() {
        assert_eq!(
            decode_or_text("旧版纯文本".as_bytes()),
            ("旧版纯文本".to_string(), Vec::new())
        );
        assert_eq!(decode(b"not binary"), None);
    }

    #[test]
    fn truncated_data_is_rejected() {
        let (body, styles) = rich();
        let bytes = encode(&body, &styles);
        for cut in 1..bytes.len() {
            assert!(decode(&bytes[..cut]).is_none(), "截断到 {cut} 字节应当解码失败");
        }
    }

    #[test]
    fn garbage_bytes_never_panic() {
        let bytes = b"QJNT\x01\xff\xff\xff\xffhello";
        assert!(decode(bytes).is_none());
        assert_eq!(decode_or_text(&[0xff, 0xfe]), (String::new(), Vec::new()));
    }
}
