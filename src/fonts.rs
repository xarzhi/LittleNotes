//! 字体加载与导入：解析字体族名、把字体注册到 GPUI 文本系统。

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui_kit::App;
use serde::{Deserialize, Serialize};

/// 应用内置的默认界面字体：随 exe 一起编译，不依赖用户目录或系统是否安装。
pub const DEFAULT_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/three-bold-round.ttf");

/// 内置默认字体的字体族名（从字体文件自身解析一次后缓存）。
pub fn default_font_family() -> &'static str {
    static FAMILY: OnceLock<String> = OnceLock::new();
    FAMILY
        .get_or_init(|| {
            parse_family_name(DEFAULT_FONT_BYTES)
                .unwrap_or_else(|| "Three Bold Round".to_string())
        })
        .as_str()
}

/// 启动时把内置默认字体注册到 GPUI 文本系统，保证设置界面字体前它已可用。
pub fn register_default_font(cx: &mut App) {
    let _ = cx
        .text_system()
        .add_fonts(vec![Cow::Borrowed(DEFAULT_FONT_BYTES)]);
}

/// 用户上传并保存在数据目录里的字体。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadedFont {
    /// 字体族名，用于设置 `font_family`。
    pub family: String,
    /// 保存在字体目录中的文件名。
    pub file_name: String,
}

pub fn fonts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("fonts")
}

fn supported_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("ttf") | Some("otf") | Some("ttc")
    )
}

/// 从字体文件的 name 表中解析字体族名，优先使用英文（Windows 0x0409）名称。
pub fn parse_family_name(bytes: &[u8]) -> Option<String> {
    let count = ttf_parser::fonts_in_collection(bytes)
        .unwrap_or(1)
        .max(1);
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(bytes, index) else {
            continue;
        };
        let mut best: Option<(u8, String)> = None;
        for name in face.names() {
            if name.name_id != ttf_parser::name_id::FAMILY {
                continue;
            }
            let Some(text) = name.to_string() else {
                continue;
            };
            let text = text.trim().to_string();
            if text.is_empty() {
                continue;
            }
            let rank = match name.platform_id {
                ttf_parser::PlatformId::Windows if name.language_id == 0x0409 => 3,
                ttf_parser::PlatformId::Windows => 2,
                ttf_parser::PlatformId::Unicode => 1,
                _ => 0,
            };
            if best.as_ref().map(|(r, _)| rank > *r).unwrap_or(true) {
                best = Some((rank, text));
            }
        }
        if let Some((_, family)) = best {
            return Some(family);
        }
    }
    None
}

/// 读取字体目录里的全部字体并注册到文本系统，返回字体清单。
pub fn load_font_dir(cx: &mut App, dir: &Path) -> Vec<UploadedFont> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && supported_extension(path))
        .collect();
    files.sort();

    let mut fonts = Vec::new();
    let mut payloads: Vec<Cow<'static, [u8]>> = Vec::new();
    for path in files {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Some(family) = parse_family_name(&bytes) else {
            continue;
        };
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        fonts.push(UploadedFont { family, file_name });
        payloads.push(Cow::Owned(bytes));
    }
    if !payloads.is_empty() {
        // 单个字体文件损坏时，add_fonts 可能报错；逐个注册可以跳过坏文件。
        let _ = cx.text_system().add_fonts(payloads);
    }
    fonts
}

fn unique_target(dir: &Path, source: &Path) -> PathBuf {
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "font".to_string());
    let ext = source
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "ttf".to_string());
    let mut candidate = dir.join(format!("{stem}.{ext}"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem}-{counter}.{ext}"));
        counter += 1;
    }
    candidate
}

/// 导入字体文件：复制到字体目录、注册到文本系统，并返回字体信息。
pub fn import_font(cx: &mut App, dir: &Path, source: &Path) -> Result<UploadedFont, String> {
    if !supported_extension(source) {
        return Err("请选择 .ttf、.otf 或 .ttc 格式的字体文件".to_string());
    }
    let bytes = fs::read(source).map_err(|err| format!("读取字体文件失败：{err}"))?;
    let family = parse_family_name(&bytes)
        .ok_or_else(|| "无法识别这个字体文件，请换一个字体试试".to_string())?;
    fs::create_dir_all(dir).map_err(|err| format!("创建字体目录失败：{err}"))?;
    let target = unique_target(dir, source);
    fs::write(&target, &bytes).map_err(|err| format!("保存字体文件失败：{err}"))?;
    cx.text_system()
        .add_fonts(vec![Cow::Owned(bytes)])
        .map_err(|err| format!("注册字体失败：{err}"))?;
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(UploadedFont { family, file_name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsupported_extensions() {
        let dir = std::env::temp_dir().join("qingjian-font-test");
        let fake = dir.join("note.txt");
        assert!(!supported_extension(&fake));
        assert!(supported_extension(Path::new("C:/Windows/Fonts/msyh.ttc")));
        assert!(supported_extension(Path::new("font.OTF")));
    }

    #[test]
    fn parses_family_from_system_font_when_available() {
        // 在 Windows 上尝试解析系统字体；测试环境没有该字体时跳过。
        let candidates = [
            "C:/Windows/Fonts/msyh.ttc",
            "C:/Windows/Fonts/simhei.ttf",
            "C:/Windows/Fonts/arial.ttf",
        ];
        for candidate in candidates {
            let path = Path::new(candidate);
            if let Ok(bytes) = fs::read(path) {
                let family = parse_family_name(&bytes);
                assert!(family.is_some(), "expected a family name for {candidate}");
                return;
            }
        }
    }

    #[test]
    fn rejects_garbage_font_data() {
        assert!(parse_family_name(b"not a font").is_none());
    }

    #[test]
    fn builtin_font_has_family_and_covers_chinese() {
        assert!(!default_font_family().is_empty());
        let face = ttf_parser::Face::parse(DEFAULT_FONT_BYTES, 0).expect("builtin font parses");
        for ch in "小纸条无标题便签字体设置一二三ABCabc0123".chars() {
            assert!(face.glyph_index(ch).is_some(), "missing glyph for {ch}");
        }
    }
}
