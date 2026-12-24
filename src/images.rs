//! 便签图片附件：把外部图片（文件选择、剪贴板、拖放）复制到数据目录 `images/`，
//! 并把正文里的图片目标解析成磁盘路径。
//!
//! 正文中的图片写作独占一行的 `![描述](img:文件名)`；`img:` 前缀指向数据目录的
//! `images/`，其余目标按普通文件路径处理，方便手动引用本机图片。

use std::fs;
use std::path::{Path, PathBuf};

/// 图片标记的前缀：`img:文件名` 指向数据目录下的 `images/`。
pub const IMAGE_PREFIX: &str = "img:";

/// 单张图片的大小上限。
pub const MAX_IMAGE_BYTES: u64 = 40 * 1024 * 1024;

/// 允许的图片扩展名（小写，不含点）。与 GPUI 的图片解码器保持一致。
pub const SUPPORTED_EXTENSIONS: [&str; 11] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "tif", "tiff", "ico", "pnm",
];

pub fn images_dir(data_root: &Path) -> PathBuf {
    data_root.join("images")
}

/// 返回受支持的图片扩展名（小写）；不是图片文件时返回 `None`。
pub fn supported_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    SUPPORTED_EXTENSIONS
        .contains(&ext.as_str())
        .then_some(ext)
}

fn sanitize_stem(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | ' '))
        .collect();
    let stem: String = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(20)
        .collect();
    if stem.is_empty() {
        "image".to_string()
    } else {
        stem
    }
}

fn unique_name(dir: &Path, stem: &str, ext: &str) -> String {
    loop {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("{stem}-{}.{ext}", &suffix[..8]);
        if !dir.join(&name).exists() {
            return name;
        }
    }
}

fn write_new_file(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|err| format!("无法创建图片目录：{err}"))?;
    let name = unique_name(dir, stem, ext);
    fs::write(dir.join(&name), bytes).map_err(|err| format!("保存图片失败：{err}"))?;
    Ok(name)
}

/// 把外部图片文件复制到数据目录，返回保存的文件名（不含目录）。
pub fn import_image(dir: &Path, source: &Path) -> Result<String, String> {
    let ext = supported_extension(source)
        .ok_or_else(|| "仅支持 PNG、JPG、GIF、WEBP、BMP 或 SVG 图片".to_string())?;
    let meta = fs::metadata(source).map_err(|_| "找不到这张图片，可能已被移动或删除".to_string())?;
    if !meta.is_file() {
        return Err("请选择一张图片文件".to_string());
    }
    if meta.len() == 0 {
        return Err("图片文件是空的".to_string());
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return Err("图片太大了（最大 40 MB）".to_string());
    }
    let bytes = fs::read(source).map_err(|err| format!("读取图片失败：{err}"))?;
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    write_new_file(dir, &sanitize_stem(stem), &ext, &bytes)
}

/// 把内存中的图片字节（例如剪贴板图片）保存到数据目录，返回保存的文件名。
pub fn import_image_bytes(
    dir: &Path,
    bytes: &[u8],
    ext: &str,
    alt_hint: &str,
) -> Result<String, String> {
    let ext = ext.to_ascii_lowercase();
    if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("不支持的图片格式：{ext}"));
    }
    if bytes.is_empty() {
        return Err("图片内容为空".to_string());
    }
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("图片太大了（最大 40 MB）".to_string());
    }
    write_new_file(dir, &sanitize_stem(alt_hint), &ext, bytes)
}

/// 解析正文里的图片目标：`img:文件名` 指向数据目录的 `images/`（只取文件名，
/// 防止路径穿越），其余按普通文件路径处理。
pub fn resolve_target(dir: &Path, target: &str) -> PathBuf {
    let target = target.trim();
    if let Some(name) = target.strip_prefix(IMAGE_PREFIX) {
        let name = Path::new(name)
            .file_name()
            .map(Path::new)
            .unwrap_or_else(|| Path::new(name));
        dir.join(name)
    } else {
        PathBuf::from(target)
    }
}

/// 解析常见图片格式的像素尺寸（PNG / JPEG / GIF / BMP / WEBP）。
///
/// 只读取文件头，用于在排版时按原始宽高比缩放图片。无法识别时返回 `None`，
/// 调用方会退回到一个默认大小的展示框。
pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    fn be16(bytes: &[u8], at: usize) -> Option<u32> {
        let slice = bytes.get(at..at + 2)?;
        Some(u16::from_be_bytes([slice[0], slice[1]]) as u32)
    }
    fn be32(bytes: &[u8], at: usize) -> Option<u32> {
        let slice = bytes.get(at..at + 4)?;
        Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }
    fn le16(bytes: &[u8], at: usize) -> Option<u32> {
        let slice = bytes.get(at..at + 2)?;
        Some(u16::from_le_bytes([slice[0], slice[1]]) as u32)
    }
    fn le32(bytes: &[u8], at: usize) -> Option<u32> {
        let slice = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let width = be32(bytes, 16)?;
        let height = be32(bytes, 20)?;
        return (width > 0 && height > 0).then_some((width, height));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let width = le16(bytes, 6)?;
        let height = le16(bytes, 8)?;
        return (width > 0 && height > 0).then_some((width, height));
    }
    if bytes.starts_with(b"BM") && bytes.len() >= 26 {
        let width = le32(bytes, 18)? as i32;
        let height = (le32(bytes, 22)? as i32).abs() as u32;
        let width = width.unsigned_abs();
        return (width > 0 && height > 0).then_some((width, height));
    }
    if bytes.starts_with(b"\xff\xd8") {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            let length = be16(bytes, i + 2)? as usize;
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                let height = be16(bytes, i + 5)?;
                let width = be16(bytes, i + 7)?;
                return (width > 0 && height > 0).then_some((width, height));
            }
            if length < 2 {
                break;
            }
            i += 2 + length;
        }
        return None;
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        match bytes.get(12..16)? {
            b"VP8X" => {
                let low = |at: usize| -> Option<u32> {
                    Some(
                        (bytes.get(at).copied()? as u32)
                            | ((bytes.get(at + 1).copied()? as u32) << 8)
                            | ((bytes.get(at + 2).copied()? as u32) << 16),
                    )
                };
                let width = 1 + low(24)?;
                let height = 1 + low(27)?;
                return Some((width, height));
            }
            b"VP8 " => {
                if bytes.get(23..26)? != [0x9D, 0x01, 0x2A] {
                    return None;
                }
                let width = le16(bytes, 26)? & 0x3FFF;
                let height = le16(bytes, 28)? & 0x3FFF;
                return (width > 0 && height > 0).then_some((width, height));
            }
            b"VP8L" => {
                let b = bytes.get(21..25)?;
                let bits = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let width = (bits & 0x3FFF) + 1;
                let height = ((bits >> 14) & 0x3FFF) + 1;
                return Some((width, height));
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("qingjian-images-{name}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn supported_extensions_are_recognized_case_insensitively() {
        assert_eq!(supported_extension(Path::new("a/b/照片.PNG")), Some("png".to_string()));
        assert_eq!(supported_extension(Path::new("x.jpeg")), Some("jpeg".to_string()));
        assert_eq!(supported_extension(Path::new("x.txt")), None);
        assert_eq!(supported_extension(Path::new("noext")), None);
    }

    #[test]
    fn import_image_copies_with_readable_unique_name() {
        let root = temp_dir("import");
        let source = root.join("海边 日落.png");
        fs::write(&source, b"\x89PNG fake").unwrap();
        let dir = images_dir(&root);

        let first = import_image(&dir, &source).unwrap();
        let second = import_image(&dir, &source).unwrap();
        assert!(first.starts_with("海边-日落-"), "{first}");
        assert!(first.ends_with(".png"));
        assert_ne!(first, second, "each import gets its own file");
        assert_eq!(fs::read(dir.join(&first)).unwrap(), b"\x89PNG fake");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn import_image_rejects_non_images_and_empty_files() {
        let root = temp_dir("reject");
        let text = root.join("note.txt");
        fs::write(&text, b"hello").unwrap();
        assert!(import_image(&images_dir(&root), &text).is_err());

        let empty = root.join("empty.png");
        fs::write(&empty, b"").unwrap();
        assert!(import_image(&images_dir(&root), &empty).is_err());

        assert!(import_image(&images_dir(&root), &root.join("missing.png")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn import_image_bytes_writes_bytes_with_extension() {
        let root = temp_dir("bytes");
        let dir = images_dir(&root);
        let name = import_image_bytes(&dir, b"GIF89a", "GIF", "剪贴板图片").unwrap();
        assert!(name.starts_with("剪贴板图片-"));
        assert!(name.ends_with(".gif"));
        assert_eq!(fs::read(dir.join(&name)).unwrap(), b"GIF89a");

        assert!(import_image_bytes(&dir, b"", "png", "x").is_err());
        assert!(import_image_bytes(&dir, b"12", "exe", "x").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_target_maps_img_prefix_into_images_dir_and_blocks_traversal() {
        let dir = Path::new("C:/data/images");
        assert_eq!(resolve_target(dir, "img:cat.png"), dir.join("cat.png"));
        assert_eq!(resolve_target(dir, "img:../../secret.txt"), dir.join("secret.txt"));
        assert_eq!(resolve_target(dir, " C:/photos/a.jpg "), PathBuf::from("C:/photos/a.jpg"));
    }
}
