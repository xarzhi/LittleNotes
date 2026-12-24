//! 数据备份与导出：把便签导出为 Markdown、读写 JSON 备份，以及在资源管理器中打开目录。
//!
//! 这里只做纯文件层面的转换，不依赖 GPUI，便于单元测试；设置页的按钮直接调用这些函数。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};

use crate::model::Note;
use crate::store::{AppData, UNCATEGORIZED};

/// 项目主页地址（「关于与维护」里打开）。
pub const APP_REPO_URL: &str = "https://github.com/xarzhi/LittleNotes";

/// 在系统文件管理器中打开目录（或选中某个路径）。直接调用系统 API，不经过 shell。
pub fn open_path(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("无法打开资源管理器：{err}"))
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("无法打开 Finder：{err}"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("无法打开文件管理器：{err}"))
    }
}

/// 用标题和 id 前缀生成安全的文件名（去掉路径分隔符与 Windows 保留字符）。
fn file_stem_for(note: &Note) -> String {
    const FORBIDDEN: &str = "\\/:*?\"<>|\r\n\t";
    let cleaned: String = note
        .display_title()
        .chars()
        .map(|ch| {
            if FORBIDDEN.contains(ch) || ch.is_control() {
                '-'
            } else {
                ch
            }
        })
        .collect();
    let stem: String = cleaned
        .trim()
        .trim_matches('.')
        .chars()
        .take(40)
        .collect::<String>()
        .trim()
        .to_string();
    let stem = if stem.is_empty() {
        "无标题便签".to_string()
    } else {
        stem
    };
    let short_id: String = note.id.chars().take(8).collect();
    format!("{stem}-{short_id}")
}

/// 把一张便签转成 Markdown 文本：标题 + 元信息 + 原始正文（保留待办、引用等块级前缀）。
pub fn note_to_markdown(note: &Note) -> String {
    let title = note.display_title();
    let category = if note.category.trim().is_empty() {
        UNCATEGORIZED
    } else {
        note.category.trim()
    };
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(title);
    out.push_str("\n\n");
    out.push_str(&format!("- 分类：{category}\n"));
    out.push_str(&format!(
        "- 创建：{}\n",
        note.created_at.format("%Y-%m-%d %H:%M")
    ));
    out.push_str(&format!(
        "- 修改：{}\n",
        note.updated_at.format("%Y-%m-%d %H:%M")
    ));
    if note.pinned {
        out.push_str("- 置顶：是\n");
    }
    if note.favorite {
        out.push_str("- 收藏：是\n");
    }
    out.push_str("\n---\n\n");
    let body = note.body.trim_end();
    if body.is_empty() {
        out.push_str("（这张便签还没有正文）\n");
    } else {
        out.push_str(body);
        out.push('\n');
    }
    out
}

/// 把全部未删除的便签导出到 `parent` 目录下新建的 `小纸条导出-时间戳/` 里。
/// 返回（导出的便签数量，输出目录）。
pub fn export_markdown(
    notes: &[Note],
    parent: &Path,
    now: DateTime<Local>,
) -> Result<(usize, PathBuf), String> {
    let folder = parent.join(format!("小纸条导出-{}", now.format("%Y%m%d-%H%M%S")));
    fs::create_dir_all(&folder).map_err(|err| format!("无法创建导出目录：{err}"))?;
    let mut count = 0usize;
    for note in notes.iter().filter(|note| !note.trashed) {
        let path = folder.join(format!("{}.md", file_stem_for(note)));
        fs::write(&path, note_to_markdown(note))
            .map_err(|err| format!("写入 {} 失败：{err}", path.display()))?;
        count += 1;
    }
    Ok((count, folder))
}

/// 把完整数据（便签、分类、设置）写成 JSON 备份文件。
pub fn export_json(data: &AppData, path: &Path) -> Result<(), String> {
    let json = serde_json::to_string_pretty(data)
        .map_err(|err| format!("序列化备份失败：{err}"))?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| format!("无法创建备份目录：{err}"))?;
        }
    }
    fs::write(path, json).map_err(|err| format!("写入备份失败：{err}"))
}

/// 读取 JSON 备份文件；格式不合法时返回可读的错误信息。
pub fn read_json_backup(path: &Path) -> Result<AppData, String> {
    let raw = fs::read_to_string(path).map_err(|err| format!("读取备份失败：{err}"))?;
    serde_json::from_str::<AppData>(&raw).map_err(|err| format!("这不是有效的小纸条备份：{err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NoteColor;
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("xiaozhitiao-backup-test-{nanos}")).join(name)
    }

    fn sample_note(title: &str) -> Note {
        let mut note = Note::new(NoteColor::Cream, "工作");
        note.title = title.to_string();
        note.body = "第一行\n☐ 待办".to_string();
        note.pinned = true;
        note
    }

    #[test]
    fn markdown_export_writes_one_file_per_live_note() {
        let dir = temp_dir("md");
        let mut archived = sample_note("已归档?");
        archived.archived = true;
        let mut trashed = sample_note("已删除");
        trashed.trashed = true;
        let notes = vec![sample_note("会议/记录"), archived, trashed];

        let (count, folder) = export_markdown(&notes, &dir, Local::now()).unwrap();
        assert_eq!(count, 2, "回收站里的便签不导出");
        let files: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(files.len(), 2);
        assert!(folder.join(format!("{}.md", file_stem_for(&notes[0]))).exists());
        // 路径分隔符被替换，文件名里不会再出现子目录。
        assert!(file_stem_for(&notes[0]).contains("会议-记录"));
        let text = fs::read_to_string(folder.join(format!("{}.md", file_stem_for(&notes[0])))).unwrap();
        assert!(text.contains("# 会议/记录"));
        assert!(text.contains("- 分类：工作"));
        assert!(text.contains("☐ 待办"));
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn json_backup_roundtrip_keeps_notes_and_categories() {
        let dir = temp_dir("json");
        let data = AppData {
            version: crate::store::DATA_VERSION,
            theme: crate::model::ThemePref::System,
            categories: vec!["工作".to_string(), "灵感".to_string()],
            notes: vec![sample_note("备份测试")],
            settings: crate::store::Settings {
                trash_retention_days: 7,
                ..Default::default()
            },
            open_notes: Vec::new(),
        };
        let path = dir.join("backup.json");
        export_json(&data, &path).unwrap();
        let loaded = read_json_backup(&path).unwrap();
        assert_eq!(loaded.notes.len(), 1);
        assert_eq!(loaded.notes[0].title, "备份测试");
        assert_eq!(loaded.categories, data.categories);
        assert_eq!(loaded.theme, crate::model::ThemePref::System);
        assert_eq!(loaded.settings.trash_retention_days, 7);

        fs::write(&path, "not json").unwrap();
        assert!(read_json_backup(&path).is_err());
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }
}
