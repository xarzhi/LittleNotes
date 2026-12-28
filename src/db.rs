//! SQLite 持久化层。
//!
//! 所有数据都放在数据目录下的 `qingjian.db` 里：
//!
//! - `notes`：每张便签一行。包含 id、标题、内容（BLOB，见 `content` 模块）、
//!   纸色、分组 id、置顶 / 收藏 / 归档标记、删除时间、创建与修改时间，
//!   以及这张便签独立窗口上次的位置与尺寸（`window_x/y/width/height`）。
//! - `categories`：分组（分类）表，`notes.category_id` 指向它；`未分类` 是
//!   一条 `is_system = 1` 的保留记录，不出现在侧边栏列表里。
//! - `settings`：主题、界面字体、开机自启等应用设置（键值对）。
//! - `meta`：结构版本与初始化标记。
//!
//! `Database::save` 只写入相比上次落库有变化的便签 / 分组 / 设置，整个过程
//! 在一个事务里完成，因此每次打字、拖动窗口都只是更新一条便签记录。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};

use crate::content;
use crate::model::{CardDensity, CloseAction, Note, NoteColor, NoteSize, ThemePref, WindowGeometry};
use crate::richtext;
use crate::store::{AppData, Settings, UNCATEGORIZED};

/// 当前数据库结构版本，保存在 `meta.schema_version`。
pub const SCHEMA_VERSION: i64 = 2;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS categories (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    position   INTEGER NOT NULL DEFAULT 0,
    is_system  INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS notes (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL DEFAULT '',
    content      BLOB NOT NULL,
    color        TEXT NOT NULL DEFAULT 'cream',
    category_id  INTEGER NOT NULL REFERENCES categories(id),
    pinned       INTEGER NOT NULL DEFAULT 0,
    favorite     INTEGER NOT NULL DEFAULT 0,
    archived     INTEGER NOT NULL DEFAULT 0,
    deleted_at   INTEGER,
    locked       INTEGER NOT NULL DEFAULT 0,
    manual_order INTEGER NOT NULL DEFAULT 0,
    reminders    TEXT NOT NULL DEFAULT '[]',
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    window_x     REAL,
    window_y     REAL,
    window_width REAL,
    window_height REAL
);

CREATE INDEX IF NOT EXISTS idx_notes_category ON notes(category_id);
CREATE INDEX IF NOT EXISTS idx_notes_updated  ON notes(updated_at);
CREATE INDEX IF NOT EXISTS idx_notes_deleted  ON notes(deleted_at);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

const META_INITIALIZED: &str = "initialized";

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn to_millis(t: DateTime<Local>) -> i64 {
    t.timestamp_millis()
}

fn from_millis(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

fn color_to_str(color: NoteColor) -> &'static str {
    match color {
        NoteColor::Cream => "cream",
        NoteColor::Peach => "peach",
        NoteColor::Rose => "rose",
        NoteColor::Lavender => "lavender",
        NoteColor::Sky => "sky",
        NoteColor::Mint => "mint",
        NoteColor::Lemon => "lemon",
        NoteColor::Stone => "stone",
    }
}

fn color_from_str(raw: &str) -> NoteColor {
    match raw {
        "peach" => NoteColor::Peach,
        "rose" => NoteColor::Rose,
        "lavender" => NoteColor::Lavender,
        "sky" => NoteColor::Sky,
        "mint" => NoteColor::Mint,
        "lemon" => NoteColor::Lemon,
        "stone" => NoteColor::Stone,
        _ => NoteColor::Cream,
    }
}

fn db_err(err: rusqlite::Error) -> String {
    err.to_string()
}

/// 表里缺列时补上该列，返回是否真的新增了列。
fn ensure_column(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(db_err)?;
    let names: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    if names.iter().any(|name| name == column) {
        return Ok(false);
    }
    conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"), [])
        .map_err(db_err)?;
    Ok(true)
}

pub struct Database {
    conn: Connection,
    /// 上次落库时的数据快照，用来算出哪些行真的变了。
    saved_notes: HashMap<String, Note>,
    saved_categories: Vec<String>,
    saved_theme: Option<ThemePref>,
    saved_settings: Option<Settings>,
    saved_open_notes: Option<Vec<String>>,
}

impl Database {
    /// 打开（或创建）数据库文件并建好表结构。
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| format!("无法创建数据目录：{err}"))?;
            }
        }
        let conn = Connection::open(path).map_err(|err| format!("无法打开数据库：{err}"))?;
        let _ = conn.busy_timeout(Duration::from_secs(5));
        // WAL 让写入更快也更抗崩溃；synchronous=NORMAL 在 WAL 下已经足够安全。
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        conn.pragma_update(None, "foreign_keys", "ON").map_err(db_err)?;
        conn.execute_batch(SCHEMA).map_err(db_err)?;

        // 旧版本数据库没有后加的列：逐列补齐，不丢失已有数据。
        ensure_column(&conn, "notes", "locked", "INTEGER NOT NULL DEFAULT 0")?;
        ensure_column(&conn, "notes", "manual_order", "INTEGER NOT NULL DEFAULT 0")?;
        ensure_column(&conn, "notes", "reminders", "TEXT NOT NULL DEFAULT '[]'")?;
        // 升级前就存在的便签按创建顺序（rowid）初始化手动排序位置；
        // 之后新建的便签都会写入非零的次序，不会被这里再次改写。
        conn.execute("UPDATE notes SET manual_order = rowid WHERE manual_order = 0", [])
            .map_err(db_err)?;

        // 保留的「未分类」分组（不出现在侧边栏，只用来接住被删除分组里的便签）。
        conn.execute(
            "INSERT OR IGNORE INTO categories (name, position, is_system, created_at)
             VALUES (?1, -1, 1, ?2)",
            params![UNCATEGORIZED, now_millis()],
        )
        .map_err(db_err)?;

        let current: Option<i64> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)?
            .and_then(|raw| raw.parse().ok());
        if current != Some(SCHEMA_VERSION) {
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![SCHEMA_VERSION.to_string()],
            )
            .map_err(db_err)?;
        }

        Ok(Self {
            conn,
            saved_notes: HashMap::new(),
            saved_categories: Vec::new(),
            saved_theme: None,
            saved_settings: None,
            saved_open_notes: None,
        })
    }

    /// 从数据库读出全部数据；数据库还是空的（从未保存过）时返回 `None`。
    pub fn load(&mut self) -> Result<Option<AppData>, String> {
        let initialized = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![META_INITIALIZED],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)?;
        if initialized.is_none() {
            return Ok(None);
        }

        let categories = self.load_categories()?;
        let theme = self
            .get_setting("theme")?
            .map(|raw| match raw.as_str() {
                "dark" => ThemePref::Dark,
                "system" => ThemePref::System,
                _ => ThemePref::Light,
            })
            .unwrap_or_default();
        let settings = self.load_settings()?;
        let open_notes: Vec<String> = self
            .get_setting("open_notes")?
            .map(|raw| {
                raw.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();

        let mut stmt = self
            .conn
            .prepare(
                "SELECT n.id, n.title, n.content, n.color, COALESCE(c.name, ?1),
                        n.pinned, n.favorite, n.archived, n.deleted_at,
                        n.created_at, n.updated_at,
                        n.window_x, n.window_y, n.window_width, n.window_height,
                        n.locked, n.manual_order, n.reminders
                 FROM notes n
                 LEFT JOIN categories c ON c.id = n.category_id
                 ORDER BY n.created_at ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![UNCATEGORIZED], |row| {
                let raw_content: Vec<u8> = row.get(2)?;
                let deleted_at: Option<i64> = row.get(8)?;
                let window = match (
                    row.get::<_, Option<f64>>(11)?,
                    row.get::<_, Option<f64>>(12)?,
                    row.get::<_, Option<f64>>(13)?,
                    row.get::<_, Option<f64>>(14)?,
                ) {
                    (Some(x), Some(y), Some(width), Some(height)) if width >= 100. && height >= 100. => {
                        Some(WindowGeometry {
                            x: x as f32,
                            y: y as f32,
                            width: width as f32,
                            height: height as f32,
                        })
                    }
                    _ => None,
                };
                let raw_reminders: String = row.get(17)?;
                let reminders = serde_json::from_str(&raw_reminders).unwrap_or_default();
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    raw_content,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)? != 0,
                    row.get::<_, i64>(6)? != 0,
                    row.get::<_, i64>(7)? != 0,
                    deleted_at,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                    window,
                    row.get::<_, i64>(15)? != 0,
                    row.get::<_, i64>(16)?,
                    reminders,
                ))
            })
            .map_err(db_err)?;

        let mut notes = Vec::new();
        for row in rows {
            let (
                id,
                title,
                raw_content,
                color,
                category,
                pinned,
                favorite,
                archived,
                deleted_at,
                created_at,
                updated_at,
                window,
                locked,
                manual_order,
                reminders,
            ) = row.map_err(db_err)?;
            let (body, styles) = content::decode_or_text(&raw_content);
            let styles = richtext::sanitize_styles(styles, &body);
            let category = if category.trim().is_empty() {
                UNCATEGORIZED.to_string()
            } else {
                category
            };
            notes.push(Note {
                id,
                title,
                body,
                styles,
                color: color_from_str(&color),
                category,
                pinned,
                favorite,
                archived,
                trashed: deleted_at.is_some(),
                locked,
                manual_order,
                reminders,
                created_at: from_millis(created_at),
                updated_at: from_millis(updated_at),
                trashed_at: deleted_at.map(from_millis),
                window,
            });
        }

        self.saved_notes = notes
            .iter()
            .map(|note| (note.id.clone(), note.clone()))
            .collect();
        self.saved_categories = categories.clone();
        self.saved_theme = Some(theme);
        self.saved_settings = Some(settings.clone());
        self.saved_open_notes = Some(open_notes.clone());

        Ok(Some(AppData {
            version: crate::store::DATA_VERSION,
            theme,
            categories,
            notes,
            settings,
            open_notes,
        }))
    }

    /// 把内存里的全部数据同步进数据库：只写有变化的部分，整批放在一个事务里。
    pub fn save(&mut self, data: &AppData) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(db_err)?;

        // 1. 分组：确保列表里的分组都存在且顺序正确，删除已被移除的分组。
        let mut name_to_id: HashMap<String, i64> = tx
            .prepare("SELECT id, name FROM categories")
            .map_err(db_err)?
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?
            .into_iter()
            .map(|(id, name)| (name.to_lowercase(), id))
            .collect();

        let fallback_id = *name_to_id
            .get(&UNCATEGORIZED.to_lowercase())
            .ok_or_else(|| "数据库缺少保留分组".to_string())?;

        let categories_changed = self.saved_categories != data.categories;
        let mut stale_categories: Vec<i64> = Vec::new();
        if categories_changed {
            for (position, name) in data.categories.iter().enumerate() {
                let key = name.to_lowercase();
                match name_to_id.get(&key) {
                    Some(id) => {
                        tx.execute(
                            "UPDATE categories SET position = ?1 WHERE id = ?2",
                            params![position as i64, id],
                        )
                        .map_err(db_err)?;
                    }
                    None => {
                        tx.execute(
                            "INSERT INTO categories (name, position, is_system, created_at)
                             VALUES (?1, ?2, 0, ?3)",
                            params![name, position as i64, now_millis()],
                        )
                        .map_err(db_err)?;
                        name_to_id.insert(key, tx.last_insert_rowid());
                    }
                }
            }
            let keep: HashSet<String> = data
                .categories
                .iter()
                .map(|name| name.to_lowercase())
                .collect();
            stale_categories = tx
                .prepare("SELECT id, name FROM categories WHERE is_system = 0")
                .map_err(db_err)?
                .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?
                .into_iter()
                .filter(|(_, name)| !keep.contains(&name.to_lowercase()))
                .map(|(id, _)| id)
                .collect();
        }

        // 2. 便签：新出现或有变化的写入 / 更新，内存里已经没有的删除。
        let mut present: HashSet<&str> = HashSet::with_capacity(data.notes.len());
        for note in &data.notes {
            present.insert(note.id.as_str());
            let unchanged = self
                .saved_notes
                .get(&note.id)
                .is_some_and(|saved| saved == note);
            if unchanged {
                continue;
            }
            let category_id = name_to_id
                .get(&note.category.to_lowercase())
                .copied()
                .unwrap_or(fallback_id);
            let blob = content::encode(&note.body, &note.styles);
            let deleted_at = if note.trashed {
                Some(to_millis(note.trashed_at.unwrap_or(note.updated_at)))
            } else {
                None
            };
            let (wx, wy, ww, wh) = match &note.window {
                Some(g) => (
                    Some(g.x as f64),
                    Some(g.y as f64),
                    Some(g.width as f64),
                    Some(g.height as f64),
                ),
                None => (None, None, None, None),
            };
            let reminders =
                serde_json::to_string(&note.reminders).unwrap_or_else(|_| "[]".to_string());
            tx.execute(
                "INSERT INTO notes (id, title, content, color, category_id,
                                    pinned, favorite, archived, deleted_at,
                                    created_at, updated_at,
                                    window_x, window_y, window_width, window_height,
                                    locked, manual_order, reminders)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                         ?16, ?17, ?18)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    content = excluded.content,
                    color = excluded.color,
                    category_id = excluded.category_id,
                    pinned = excluded.pinned,
                    favorite = excluded.favorite,
                    archived = excluded.archived,
                    deleted_at = excluded.deleted_at,
                    created_at = excluded.created_at,
                    updated_at = excluded.updated_at,
                    window_x = excluded.window_x,
                    window_y = excluded.window_y,
                    window_width = excluded.window_width,
                    window_height = excluded.window_height,
                    locked = excluded.locked,
                    manual_order = excluded.manual_order,
                    reminders = excluded.reminders",
                params![
                    note.id,
                    note.title,
                    blob,
                    color_to_str(note.color),
                    category_id,
                    note.pinned as i64,
                    note.favorite as i64,
                    note.archived as i64,
                    deleted_at,
                    to_millis(note.created_at),
                    to_millis(note.updated_at),
                    wx,
                    wy,
                    ww,
                    wh,
                    note.locked as i64,
                    note.manual_order,
                    reminders,
                ],
            )
            .map_err(db_err)?;
        }
        let removed: Vec<String> = self
            .saved_notes
            .keys()
            .filter(|id| !present.contains(id.as_str()))
            .cloned()
            .collect();
        for id in removed {
            tx.execute("DELETE FROM notes WHERE id = ?1", params![id])
                .map_err(db_err)?;
        }
        // 分组删除放在便签之后：此时已没有便签引用这些分组，不会触发外键约束。
        for id in stale_categories {
            tx.execute("DELETE FROM categories WHERE id = ?1", params![id])
                .map_err(db_err)?;
        }

        // 3. 主题与设置。
        if self.saved_theme != Some(data.theme) {
            let value = match data.theme {
                ThemePref::Light => "light",
                ThemePref::Dark => "dark",
                ThemePref::System => "system",
            };
            put_setting(&tx, "theme", Some(value))?;
        }
        if self.saved_settings.as_ref() != Some(&data.settings) {
            let s = &data.settings;
            let autostart = if s.autostart { "1" } else { "0" };
            let restore = if s.restore_note_windows { "1" } else { "0" };
            let retention = s.trash_retention_days.to_string();
            let close_action = match s.close_action {
                CloseAction::Exit => "exit",
                CloseAction::Minimize => "minimize",
            };
            let note_size = match s.default_note_size {
                NoteSize::Small => "small",
                NoteSize::Medium => "medium",
                NoteSize::Large => "large",
            };
            let density = match s.card_density {
                CardDensity::Comfortable => "comfortable",
                CardDensity::Compact => "compact",
            };
            let pairs: [(&str, Option<&str>); 12] = [
                ("autostart", Some(autostart)),
                ("font_family", s.font_family.as_deref()),
                ("hotkey_open_main", s.hotkey_open_main.as_deref()),
                ("hotkey_new_note", s.hotkey_new_note.as_deref()),
                ("close_action", Some(close_action)),
                ("restore_note_windows", Some(restore)),
                ("trash_retention_days", Some(&retention)),
                ("default_color", s.default_color.map(color_to_str)),
                ("default_category", s.default_category.as_deref()),
                ("default_note_size", Some(note_size)),
                ("card_density", Some(density)),
                ("lock_pin", s.lock_pin_hash.as_deref()),
            ];
            for (key, value) in pairs {
                put_setting(&tx, key, value)?;
            }
        }
        if self.saved_open_notes.as_deref() != Some(data.open_notes.as_slice()) {
            let joined = data.open_notes.join("\n");
            if joined.is_empty() {
                put_setting(&tx, "open_notes", None)?;
            } else {
                put_setting(&tx, "open_notes", Some(&joined))?;
            }
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, '1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![META_INITIALIZED],
        )
        .map_err(db_err)?;

        tx.commit().map_err(db_err)?;

        self.saved_notes = data
            .notes
            .iter()
            .map(|note| (note.id.clone(), note.clone()))
            .collect();
        self.saved_categories = data.categories.clone();
        self.saved_theme = Some(data.theme);
        self.saved_settings = Some(data.settings.clone());
        self.saved_open_notes = Some(data.open_notes.clone());
        Ok(())
    }

    /// 用 SQLite 在线备份（`VACUUM INTO`）把数据库一致地写出到 `path`（目标文件不能已存在）。
    pub fn backup_to(&self, path: &Path) -> Result<(), String> {
        self.conn
            .execute("VACUUM INTO ?1", params![path.to_string_lossy()])
            .map_err(|err| format!("数据库备份失败：{err}"))?;
        Ok(())
    }

    fn load_settings(&self) -> Result<Settings, String> {
        let color = match self.get_setting("default_color")?.as_deref() {
            Some("cream") => Some(NoteColor::Cream),
            Some("peach") => Some(NoteColor::Peach),
            Some("rose") => Some(NoteColor::Rose),
            Some("lavender") => Some(NoteColor::Lavender),
            Some("sky") => Some(NoteColor::Sky),
            Some("mint") => Some(NoteColor::Mint),
            Some("lemon") => Some(NoteColor::Lemon),
            Some("stone") => Some(NoteColor::Stone),
            _ => None,
        };
        let close_action = match self.get_setting("close_action")?.as_deref() {
            Some("minimize") => CloseAction::Minimize,
            _ => CloseAction::Exit,
        };
        let default_note_size = match self.get_setting("default_note_size")?.as_deref() {
            Some("small") => NoteSize::Small,
            Some("large") => NoteSize::Large,
            _ => NoteSize::Medium,
        };
        let card_density = match self.get_setting("card_density")?.as_deref() {
            Some("compact") => CardDensity::Compact,
            _ => CardDensity::Comfortable,
        };
        let default_category = self
            .get_setting("default_category")?
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty());
        Ok(Settings {
            autostart: self.get_setting("autostart")?.as_deref() == Some("1"),
            font_family: self.get_setting("font_family")?,
            hotkey_open_main: self.get_setting("hotkey_open_main")?,
            hotkey_new_note: self.get_setting("hotkey_new_note")?,
            close_action,
            restore_note_windows: self.get_setting("restore_note_windows")?.as_deref() == Some("1"),
            trash_retention_days: self
                .get_setting("trash_retention_days")?
                .and_then(|raw| raw.parse::<u16>().ok())
                .unwrap_or(0),
            default_color: color,
            default_category,
            default_note_size,
            card_density,
            lock_pin_hash: self.get_setting("lock_pin")?,
        })
    }

    fn load_categories(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT name FROM categories WHERE is_system = 0
                 ORDER BY position ASC, id ASC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
    }

    fn get_setting(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(db_err)
    }
}

/// 写入或删除一项设置（`None` 表示删除该键）。
fn put_setting(conn: &Connection, key: &str, value: Option<&str>) -> Result<(), String> {
    match value {
        Some(value) => {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(db_err)?;
        }
        None => {
            conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
                .map_err(db_err)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::richtext::{SpanStyle, StyleSpan};
    use crate::store::{DATA_VERSION, default_categories};
    use std::env;
    use std::path::PathBuf;

    fn default_data() -> AppData {
        AppData {
            version: DATA_VERSION,
            theme: ThemePref::Light,
            categories: default_categories(),
            notes: Vec::new(),
            settings: Settings::default(),
            open_notes: Vec::new(),
        }
    }

    fn temp_db(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir()
            .join(format!("qingjian-db-test-{nanos}"))
            .join(name)
    }

    fn sample_note(title: &str) -> Note {
        let now = Local::now();
        Note {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.to_string(),
            body: "正文 content\n☐ 待办".to_string(),
            styles: vec![StyleSpan::new(
                0,
                "正文".len(),
                SpanStyle {
                    bold: true,
                    color: Some(0xD9534F),
                    link: Some("https://gpui.rs".to_string()),
                    ..Default::default()
                },
            )],
            color: NoteColor::Mint,
            category: "工作".to_string(),
            pinned: true,
            favorite: false,
            archived: false,
            trashed: false,
            locked: true,
            manual_order: 7,
            reminders: vec![crate::model::Reminder {
                id: "r1".to_string(),
                text: "待办".to_string(),
                at: now + chrono::Duration::minutes(30),
                fired: false,
            }],
            created_at: now,
            updated_at: now,
            trashed_at: None,
            window: Some(WindowGeometry {
                x: 120.5,
                y: 88.0,
                width: 460.0,
                height: 640.0,
            }),
        }
    }

    fn sample_data() -> AppData {
        AppData {
            version: crate::store::DATA_VERSION,
            theme: ThemePref::Dark,
            categories: vec!["工作".to_string(), "旅行".to_string()],
            notes: vec![sample_note("第一张"), {
                let mut n = sample_note("第二张");
                n.trashed = true;
                n.trashed_at = Some(Local::now());
                n.window = None;
                n
            }],
            settings: Settings {
                autostart: true,
                font_family: Some("Microsoft YaHei".to_string()),
                hotkey_open_main: Some("Ctrl+Alt+O".to_string()),
                hotkey_new_note: None,
                close_action: CloseAction::Minimize,
                restore_note_windows: true,
                trash_retention_days: 30,
                default_color: Some(NoteColor::Mint),
                default_category: Some("旅行".to_string()),
                default_note_size: NoteSize::Large,
                card_density: CardDensity::Compact,
                lock_pin_hash: Some("test-pin-hash".to_string()),
            },
            open_notes: vec!["n1".to_string(), "n2".to_string()],
        }
    }

    #[test]
    fn fresh_database_is_empty_until_saved() {
        let path = temp_db("fresh.db");
        let mut db = Database::open(&path).unwrap();
        assert!(db.load().unwrap().is_none());

        db.save(&default_data()).unwrap();
        let loaded = db.load().unwrap().expect("保存过后就不是空库了");
        assert!(loaded.notes.is_empty());
        assert_eq!(loaded.categories, default_categories());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn roundtrip_preserves_notes_categories_settings_and_window_geometry() {
        let path = temp_db("roundtrip.db");
        let data = sample_data();
        {
            let mut db = Database::open(&path).unwrap();
            db.save(&data).unwrap();
        }

        // 重新打开文件，模拟重启应用。
        let mut db = Database::open(&path).unwrap();
        let loaded = db.load().unwrap().expect("能读回数据");
        assert_eq!(loaded.theme, ThemePref::Dark);
        assert_eq!(loaded.categories, data.categories);
        assert_eq!(loaded.settings, data.settings);
        assert_eq!(loaded.notes.len(), 2);
        for (got, want) in loaded.notes.iter().zip(&data.notes) {
            assert_eq!(got.id, want.id);
            assert_eq!(got.title, want.title);
            assert_eq!(got.body, want.body);
            assert_eq!(got.styles, want.styles);
            assert_eq!(got.color, want.color);
            assert_eq!(got.category, want.category);
            assert_eq!(got.pinned, want.pinned);
            assert_eq!(got.archived, want.archived);
            assert_eq!(got.trashed, want.trashed);
            assert_eq!(got.trashed_at.is_some(), want.trashed_at.is_some());
            // 数据库以毫秒精度保存时间。
            assert_eq!(got.created_at.timestamp_millis(), want.created_at.timestamp_millis());
            assert_eq!(got.updated_at.timestamp_millis(), want.updated_at.timestamp_millis());
            assert_eq!(got.window, want.window);
            assert_eq!(got.locked, want.locked);
            assert_eq!(got.manual_order, want.manual_order);
            assert_eq!(got.reminders.len(), want.reminders.len());
            for (a, b) in got.reminders.iter().zip(&want.reminders) {
                assert_eq!(a.id, b.id);
                assert_eq!(a.text, b.text);
                assert_eq!(a.fired, b.fired);
                assert_eq!(a.at.timestamp_millis(), b.at.timestamp_millis());
            }
            assert_eq!(loaded.settings.lock_pin_hash.as_deref(), Some("test-pin-hash"));
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn save_updates_deletes_and_moves_notes_between_categories() {
        let path = temp_db("update.db");
        let mut db = Database::open(&path).unwrap();
        let mut data = sample_data();
        db.save(&data).unwrap();

        // 修改第二张：取消回收站、改分组、改窗口尺寸；删除第一张；新增一个分组。
        let removed_id = data.notes[0].id.clone();
        data.notes.remove(0);
        let second = &mut data.notes[0];
        second.trashed = false;
        second.trashed_at = None;
        second.category = "旅行".to_string();
        second.window = Some(WindowGeometry {
            x: -20.0,
            y: 10.0,
            width: 380.0,
            height: 520.0,
        });
        data.categories = vec!["旅行".to_string(), "灵感".to_string()];

        db.save(&data).unwrap();
        let loaded = db.load().unwrap().unwrap();
        assert_eq!(loaded.notes.len(), 1);
        assert_ne!(loaded.notes[0].id, removed_id);
        assert!(!loaded.notes[0].trashed);
        assert_eq!(loaded.notes[0].category, "旅行");
        assert_eq!(loaded.notes[0].window.unwrap().width, 380.0);
        assert_eq!(loaded.categories, vec!["旅行".to_string(), "灵感".to_string()]);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn notes_referencing_a_deleted_category_fall_back_to_uncategorized() {
        let path = temp_db("fallback.db");
        let mut db = Database::open(&path).unwrap();
        let mut data = sample_data();
        data.categories = vec!["旅行".to_string()];
        data.notes[0].category = UNCATEGORIZED.to_string();
        db.save(&data).unwrap();

        let loaded = db.load().unwrap().unwrap();
        assert_eq!(loaded.notes[0].category, UNCATEGORIZED);
        assert_eq!(loaded.categories, vec!["旅行".to_string()]);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn backup_to_writes_an_independent_snapshot() {
        let dir = temp_db("backup");
        let path = dir.parent().unwrap().join("live.db");
        let backup_path = dir.parent().unwrap().join("snapshot.db");
        let mut db = Database::open(&path).unwrap();
        db.save(&sample_data()).unwrap();
        db.backup_to(&backup_path).unwrap();
        assert!(backup_path.exists());

        // 修改原库后，快照仍是备份时的内容。
        let mut changed = sample_data();
        changed.notes.truncate(1);
        db.save(&changed).unwrap();
        let mut snapshot = Database::open(&backup_path).unwrap();
        let loaded = snapshot.load().unwrap().unwrap();
        assert_eq!(loaded.notes.len(), 2);
        assert_eq!(loaded.settings, sample_data().settings);
        assert_eq!(loaded.open_notes, vec!["n1".to_string(), "n2".to_string()]);
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn row_count_matches_note_count() {
        let path = temp_db("rows.db");
        let mut db = Database::open(&path).unwrap();
        let data = sample_data();
        db.save(&data).unwrap();
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count as usize, data.notes.len());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
