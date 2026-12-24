//! 便签存储：SQLite 持久化（见 `db` 模块）、所有修改入口、分类 / 设置，以及独立便签窗口的登记。
//!
//! 数据库文件是数据目录下的 `qingjian.db`，每张便签是一条记录（含窗口位置与尺寸）。
//! 第一次升级到 SQLite 时，如果数据目录里还有旧版的 `notes.json`，会自动把它导入
//! 数据库并把原文件改名为 `notes.migrated.json` 留作备份。
//!
//! 所有窗口共享同一个 `Entity<NotesStore>`，因此主窗口与每个便签窗口之间的
//! 内容、分类、主题与字体始终实时同步。

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use gpui_kit::{AnyWindowHandle, App, Context};
use serde::{Deserialize, Serialize};

use crate::autostart;
use crate::backup;
use crate::db::Database;
use crate::editor;
use crate::fonts::{self, UploadedFont};
use crate::hotkeys::{Hotkey, HotkeyAction};
use crate::images;
use crate::model::{
    CardDensity, CloseAction, Note, NoteColor, NoteSize, ThemePref, WindowGeometry, seed_notes,
};
use crate::native;
use crate::theme::{apply_theme, set_ui_font_family};

pub const DATA_VERSION: u32 = 2;

/// 数据库文件名（位于数据目录下）。
pub const DB_FILE: &str = "qingjian.db";
/// 旧版（JSON 时代）的数据文件名，只在升级导入时读取。
pub const LEGACY_JSON_FILE: &str = "notes.json";

/// 把旧版（v1）用标记语法保存的正文迁移成纯文本 + 样式区间。
/// 返回是否发生了迁移（需要写回磁盘）。
fn migrate_legacy_bodies(data: &mut AppData) -> bool {
    if data.version >= 2 {
        return false;
    }
    for note in &mut data.notes {
        let (body, styles) = crate::richtext::parse_legacy(&note.body);
        note.body = body;
        note.styles = styles;
    }
    true
}

/// 把每条便签的样式区间对齐到字符边界并裁到正文长度内，返回是否有修正。
fn sanitize_bodies(data: &mut AppData) -> bool {
    let mut changed = false;
    for note in &mut data.notes {
        let old = std::mem::take(&mut note.styles);
        let fixed = crate::richtext::sanitize_styles(old.clone(), &note.body);
        if fixed != old {
            changed = true;
        }
        note.styles = fixed;
    }
    changed
}

/// 删除分类后，原本属于该分类的便签会归入这个保留分类。
pub const UNCATEGORIZED: &str = "未分类";

fn default_version() -> u32 {
    DATA_VERSION
}

/// 首次启动时的预设分类。它们只是初始数据，用户可以随意删除或新增。
pub fn default_categories() -> Vec<String> {
    ["工作", "生活", "灵感", "学习", "随记"]
        .into_iter()
        .map(String::from)
        .collect()
}

fn default_image_max_height() -> u16 {
    240
}

/// 应用设置。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// 是否开机自启（与系统注册表中的真实状态保持同步）。
    #[serde(default)]
    pub autostart: bool,
    /// 界面字体族名；`None` 表示使用系统默认字体。
    #[serde(default)]
    pub font_family: Option<String>,
    /// 「打开主窗口」的全局快捷键（规范文本，如 `Alt+S`）；`None` 表示默认值。
    #[serde(default)]
    pub hotkey_open_main: Option<String>,
    /// 「新建便签」的全局快捷键（规范文本，如 `Alt+N`）；`None` 表示默认值。
    #[serde(default)]
    pub hotkey_new_note: Option<String>,
    // ---- 窗口与启动行为 ----
    /// 关闭主窗口时的行为：退出，或最小化到任务栏继续后台运行。
    #[serde(default)]
    pub close_action: CloseAction,
    /// 启动时自动重新打开上次未关闭的便签窗口。
    #[serde(default)]
    pub restore_note_windows: bool,
    // ---- 数据与备份 ----
    /// 回收站自动清理天数（0 表示不自动清理）。
    #[serde(default)]
    pub trash_retention_days: u16,
    // ---- 新建便签的默认值 ----
    /// 新便签的默认纸色；`None` 表示随机。
    #[serde(default)]
    pub default_color: Option<NoteColor>,
    /// 新便签的默认分类；`None` 表示跟随当前筛选（不在分类视图时用「随记」）。
    #[serde(default)]
    pub default_category: Option<String>,
    /// 新便签窗口的默认尺寸。
    #[serde(default)]
    pub default_note_size: NoteSize,
    // ---- 外观增强 ----
    /// 便签列表卡片的密度。
    #[serde(default)]
    pub card_density: CardDensity,
    // ---- 编辑细节 ----
    /// 便签正文里图片的最大显示高度（像素）。
    #[serde(default = "default_image_max_height")]
    pub image_max_height: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autostart: false,
            font_family: None,
            hotkey_open_main: None,
            hotkey_new_note: None,
            close_action: CloseAction::default(),
            restore_note_windows: false,
            trash_retention_days: 0,
            default_color: None,
            default_category: None,
            default_note_size: NoteSize::default(),
            card_density: CardDensity::default(),
            image_max_height: default_image_max_height(),
        }
    }
}

/// 本地数据文件的结构。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppData {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub theme: ThemePref,
    #[serde(default = "default_categories")]
    pub categories: Vec<String>,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub settings: Settings,
    /// 当前打开的独立便签窗口（便签 id），用于「启动时恢复上次打开的窗口」。
    #[serde(default)]
    pub open_notes: Vec<String>,
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            theme: ThemePref::Light,
            categories: default_categories(),
            notes: Vec::new(),
            settings: Settings::default(),
            open_notes: Vec::new(),
        }
    }
}

impl AppData {
    /// 首次启动时的数据：预设分类 + 示例便签。
    fn seeded(now: DateTime<Local>) -> Self {
        Self {
            version: DATA_VERSION,
            theme: ThemePref::Light,
            categories: default_categories(),
            notes: seed_notes(now),
            settings: Settings::default(),
            open_notes: Vec::new(),
        }
    }
}

/// 启动时从数据目录恢复数据的结果。
struct Bootstrap {
    data: AppData,
    db: Option<Database>,
    /// 是否需要立刻写回（首次建库 / 从旧版 JSON 迁移 / 写入示例便签）。
    dirty: bool,
    error: Option<String>,
}

/// 把旧版 `notes.json` 读成内存数据（自动迁移 v1 标记语法）。
/// 文件损坏时改名为备份并返回 `None`，避免把用户数据静默覆盖。
fn load_legacy_json(path: &Path, now: DateTime<Local>) -> Option<AppData> {
    if !path.exists() {
        return None;
    }
    let parsed = fs::read_to_string(path)
        .map_err(|err| err.to_string())
        .and_then(|raw| serde_json::from_str::<AppData>(&raw).map_err(|err| err.to_string()));
    match parsed {
        Ok(mut data) => {
            migrate_legacy_bodies(&mut data);
            sanitize_bodies(&mut data);
            data.version = DATA_VERSION;
            Some(data)
        }
        Err(_) => {
            let backup = path.with_file_name(format!(
                "notes.corrupt-{}.json",
                now.format("%Y%m%d-%H%M%S")
            ));
            let _ = fs::rename(path, backup);
            None
        }
    }
}

/// 打开数据目录：
/// - 已初始化的数据库直接读取；
/// - 空库优先导入旧版 `notes.json`（导入后原文件改名为 `notes.migrated.json`）；
/// - 都没有时写入示例便签并建库。
fn bootstrap(data_dir: &Path, now: DateTime<Local>) -> Bootstrap {
    let db_path = data_dir.join(DB_FILE);
    let legacy_path = data_dir.join(LEGACY_JSON_FILE);

    let mut database = match Database::open(&db_path) {
        Ok(db) => db,
        Err(err) => {
            return Bootstrap {
                data: AppData::seeded(now),
                db: None,
                dirty: false,
                error: Some(err),
            };
        }
    };

    match database.load() {
        Ok(Some(data)) => Bootstrap {
            data,
            db: Some(database),
            dirty: false,
            error: None,
        },
        Ok(None) => match load_legacy_json(&legacy_path, now) {
            Some(data) => {
                let _ = fs::rename(&legacy_path, data_dir.join("notes.migrated.json"));
                Bootstrap {
                    data,
                    db: Some(database),
                    dirty: true,
                    error: None,
                }
            }
            None => Bootstrap {
                data: AppData::seeded(now),
                db: Some(database),
                dirty: true,
                error: None,
            },
        },
        Err(err) => Bootstrap {
            data: AppData::seeded(now),
            db: None,
            dirty: false,
            error: Some(err),
        },
    }
}

/// 小纸条的数据目录。
///
/// - 可用 `QINGJIAN_DATA_DIR` 环境变量覆盖，便于测试与便携使用；
/// - 开发（debug）构建使用 `QingjianDev`，正式（release）构建使用 `Qingjian`，
///   避免开发测试数据与安装后的正式数据混在一起。
pub fn data_dir() -> PathBuf {
    if let Ok(dir) = env::var("QINGJIAN_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }

    let folder = if cfg!(debug_assertions) { "QingjianDev" } else { "Qingjian" };

    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata).join(folder);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(folder);
        }
    }

    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join(folder.to_lowercase());
        }
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join(folder.to_lowercase());
    }

    PathBuf::from(format!(".{}", folder.to_lowercase()))
}

pub struct NotesStore {
    data: AppData,
    /// SQLite 数据库；打开失败时为 `None`，此时修改只留在内存里并标记保存失败。
    db: Option<Database>,
    /// 应用数据目录（数据库、备份、图片、字体都在这里）。
    data_root: PathBuf,
    /// 最近一次探测到的系统深浅色（仅主题为「跟随系统」时影响实际配色）。
    system_dark: bool,
    fonts_dir: PathBuf,
    /// 便签图片附件的存放目录（数据目录下的 `images/`）。
    images_dir: PathBuf,
    uploaded_fonts: Vec<UploadedFont>,
    /// 当前打开的独立便签窗口：便签 id → 窗口句柄。
    note_windows: HashMap<String, AnyWindowHandle>,
    main_window: Option<AnyWindowHandle>,
    save_error: Option<String>,
}

impl NotesStore {
    /// `data_dir` 是应用数据目录：数据库放在其中的 `qingjian.db`，图片与字体各有子目录。
    pub fn new(cx: &mut Context<Self>, data_dir: PathBuf) -> Self {
        let now = Local::now();
        let boot = bootstrap(&data_dir, now);
        let mut data = boot.data;
        let db = boot.db;
        let mut dirty = boot.dirty;
        let save_error = boot.error;

        // 开机自启以注册表中的真实状态为准。
        let actual_autostart = autostart::is_enabled();
        if data.settings.autostart != actual_autostart {
            data.settings.autostart = actual_autostart;
            dirty = true;
        }

        let fonts_dir = fonts::fonts_dir(&data_dir);
        let images_dir = images::images_dir(&data_dir);
        let uploaded_fonts = fonts::load_font_dir(cx, &fonts_dir);

        // 之前选中的字体如果已经被删除，就回退到默认字体。
        if let Some(family) = data.settings.font_family.clone() {
            let installed = uploaded_fonts
                .iter()
                .any(|font| font.family.eq_ignore_ascii_case(&family))
                || cx
                    .text_system()
                    .all_font_names()
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&family));
            if !installed {
                data.settings.font_family = None;
                dirty = true;
            }
        }

        set_ui_font_family(data.settings.font_family.as_deref());
        editor::set_max_image_height(f32::from(data.settings.image_max_height));

        let mut store = Self {
            data,
            db,
            data_root: data_dir.clone(),
            system_dark: native::system_prefers_dark(),
            fonts_dir,
            images_dir,
            uploaded_fonts,
            note_windows: HashMap::new(),
            main_window: None,
            save_error,
        };
        if dirty && store.db.is_some() {
            store.persist();
        }
        let dark = store.is_dark();
        apply_theme(dark, cx);
        cx.notify();
        store
    }

    pub fn notes(&self) -> &[Note] {
        &self.data.notes
    }

    pub fn note(&self, id: &str) -> Option<&Note> {
        self.data.notes.iter().find(|note| note.id == id)
    }

    pub fn theme_pref(&self) -> ThemePref {
        self.data.theme
    }

    pub fn is_dark(&self) -> bool {
        match self.data.theme {
            ThemePref::Light => false,
            ThemePref::Dark => true,
            ThemePref::System => self.system_dark,
        }
    }

    /// 数据目录路径（设置页展示、打开目录、手动备份用）。
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// 当前所有打开的便签窗口对应的便签 id。
    pub fn open_note_ids(&self) -> &[String] {
        &self.data.open_notes
    }

    pub fn save_failed(&self) -> bool {
        self.save_error.is_some()
    }

    pub fn settings(&self) -> &Settings {
        &self.data.settings
    }

    pub fn uploaded_fonts(&self) -> &[UploadedFont] {
        &self.uploaded_fonts
    }

    // ---------- 图片附件 ----------

    /// 把外部图片文件复制进数据目录，返回保存的文件名（用于写入正文标记）。
    pub fn import_image(&mut self, source: PathBuf, cx: &mut Context<Self>) -> Result<String, String> {
        let name = images::import_image(&self.images_dir, &source)?;
        cx.notify();
        Ok(name)
    }

    /// 把剪贴板等来源的图片字节保存到数据目录，返回保存的文件名。
    pub fn import_image_bytes(
        &mut self,
        bytes: &[u8],
        ext: &str,
        alt_hint: &str,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let name = images::import_image_bytes(&self.images_dir, bytes, ext, alt_hint)?;
        cx.notify();
        Ok(name)
    }

    /// 便签图片附件目录（排版图片时用来解析相对文件名）。
    pub fn images_dir(&self) -> &Path {
        &self.images_dir
    }

    fn persist(&mut self) {
        let Some(db) = self.db.as_mut() else {
            if self.save_error.is_none() {
                self.save_error = Some("数据库不可用".to_string());
            }
            return;
        };
        match db.save(&self.data) {
            Ok(()) => {
                self.save_error = None;
            }
            Err(err) => {
                self.save_error = Some(err);
            }
        }
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        self.persist();
        cx.notify();
    }

    // ---------- 便签 ----------

    /// 新建便签并返回其 id。
    ///
    /// 分类优先继承当前筛选的分类视图，其次是设置里的默认分类，再退回「随记」；
    /// 纸色使用设置里的默认纸色，未指定时随机挑选。
    pub fn create_note(&mut self, category: Option<String>, cx: &mut Context<Self>) -> String {
        let valid = |name: &str| self.data.categories.iter().any(|existing| existing == name);
        let category = category
            .filter(|name| valid(name))
            .or_else(|| {
                self.data
                    .settings
                    .default_category
                    .clone()
                    .filter(|name| valid(name))
            })
            .or_else(|| self.data.categories.iter().find(|n| n.as_str() == "随记").cloned())
            .or_else(|| self.data.categories.first().cloned())
            .unwrap_or_else(|| UNCATEGORIZED.to_string());
        let color = self
            .data
            .settings
            .default_color
            .unwrap_or_else(NoteColor::random);
        let note = Note::new(color, category);
        let id = note.id.clone();
        self.data.notes.insert(0, note);
        self.commit(cx);
        id
    }

    fn touch(note: &mut Note) {
        note.updated_at = Local::now();
    }

    pub fn set_title(&mut self, id: &str, title: String, cx: &mut Context<Self>) -> bool {
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)
        else {
            return false;
        };
        if note.title == title {
            return false;
        }
        note.title = title;
        Self::touch(note);
        self.commit(cx);
        true
    }

    /// 同时写入正文与内联样式区间（便签窗口的编辑器走这条路径）。
    pub fn set_doc(
        &mut self,
        id: &str,
        body: String,
        styles: Vec<crate::richtext::StyleSpan>,
        cx: &mut Context<Self>,
    ) -> bool {
        let styles = crate::richtext::sanitize_styles(styles, &body);
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)
        else {
            return false;
        };
        if note.body == body && note.styles == styles {
            return false;
        }
        note.body = body;
        note.styles = styles;
        Self::touch(note);
        self.commit(cx);
        true
    }

    /// 记录某张便签窗口的位置与尺寸，下次打开这张便签时恢复。
    /// 拖动 / 缩放窗口不算编辑，所以不会改动 `updated_at`。
    pub fn set_window_geometry(
        &mut self,
        id: &str,
        geometry: WindowGeometry,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id) else {
            return false;
        };
        if note.window == Some(geometry) {
            return false;
        }
        note.window = Some(geometry);
        self.commit(cx);
        true
    }

    pub fn set_category(&mut self, id: &str, category: &str, cx: &mut Context<Self>) -> bool {
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)
        else {
            return false;
        };
        let category = if category.trim().is_empty() {
            UNCATEGORIZED
        } else {
            category
        };
        if note.category == category {
            return false;
        }
        note.category = category.to_string();
        Self::touch(note);
        self.commit(cx);
        true
    }

    pub fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) -> Option<bool> {
        let note = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)?;
        note.pinned = !note.pinned;
        let pinned = note.pinned;
        Self::touch(note);
        self.commit(cx);
        Some(pinned)
    }

    pub fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) -> Option<bool> {
        let note = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)?;
        note.favorite = !note.favorite;
        let favorite = note.favorite;
        Self::touch(note);
        self.commit(cx);
        Some(favorite)
    }

    pub fn archive_note(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)
        else {
            return false;
        };
        if note.archived {
            return false;
        }
        note.archived = true;
        Self::touch(note);
        self.commit(cx);
        true
    }

    pub fn unarchive_note(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id && !note.trashed)
        else {
            return false;
        };
        if !note.archived {
            return false;
        }
        note.archived = false;
        Self::touch(note);
        self.commit(cx);
        true
    }

    /// 把便签移到回收站（软删除）。
    pub fn trash_note(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let now = Local::now();
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id) else {
            return false;
        };
        if note.trashed {
            return false;
        }
        note.trashed = true;
        note.trashed_at = Some(now);
        note.updated_at = now;
        self.commit(cx);
        true
    }

    /// 从回收站恢复便签（保留原来的归档状态）。
    pub fn restore_note(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(note) = self.data.notes.iter_mut().find(|note| note.id == id) else {
            return false;
        };
        if !note.trashed {
            return false;
        }
        note.trashed = false;
        note.trashed_at = None;
        Self::touch(note);
        self.commit(cx);
        true
    }

    pub fn delete_forever(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let before = self.data.notes.len();
        self.data.notes.retain(|note| note.id != id);
        if self.data.notes.len() == before {
            return false;
        }
        self.commit(cx);
        true
    }

    pub fn empty_trash(&mut self, cx: &mut Context<Self>) -> usize {
        let before = self.data.notes.len();
        self.data.notes.retain(|note| !note.trashed);
        let removed = before - self.data.notes.len();
        if removed > 0 {
            self.commit(cx);
        }
        removed
    }

    // ---------- 分类 ----------

    pub fn categories(&self) -> &[String] {
        &self.data.categories
    }

    /// 新增一个自定义分类。名称不能为空、不能与「未分类」或已有分类重复。
    pub fn add_category(&mut self, raw: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let name = raw.trim();
        if name.is_empty() {
            return Err("分类名称不能为空".to_string());
        }
        if name.chars().count() > 16 {
            return Err("分类名称最多 16 个字".to_string());
        }
        if name == UNCATEGORIZED {
            return Err(format!("「{UNCATEGORIZED}」是保留名称"));
        }
        if self
            .data
            .categories
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
        {
            return Err(format!("分类「{name}」已经存在"));
        }
        self.data.categories.push(name.to_string());
        self.commit(cx);
        Ok(name.to_string())
    }

    /// 删除分类（包括默认分类）。其中的便签不会被删除，而是归入「未分类」。
    pub fn remove_category(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let before = self.data.categories.len();
        self.data.categories.retain(|existing| existing != name);
        if self.data.categories.len() == before {
            return false;
        }
        for note in &mut self.data.notes {
            if note.category == name {
                note.category = UNCATEGORIZED.to_string();
            }
        }
        self.commit(cx);
        true
    }

    // ---------- 主题、字体与设置 ----------

    pub fn set_theme(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        if self.data.theme == pref {
            return;
        }
        self.data.theme = pref;
        let dark = self.is_dark();
        apply_theme(dark, cx);
        self.commit(cx);
    }

    /// 切换浅色 / 深色：从当前实际显示的明暗切换到相反的一个（包括「跟随系统」状态）。
    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = if self.is_dark() {
            ThemePref::Light
        } else {
            ThemePref::Dark
        };
        self.set_theme(next, cx);
    }

    /// 系统深浅色发生变化（轮询检测到）时调用；仅在「跟随系统」下触发界面重绘。
    pub fn set_system_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.system_dark == dark {
            return;
        }
        self.system_dark = dark;
        if self.data.theme == ThemePref::System {
            apply_theme(dark, cx);
            cx.notify();
        }
    }

    /// 切换界面字体；传入 `None` 恢复系统默认字体。
    pub fn set_font_family(&mut self, family: Option<String>, cx: &mut Context<Self>) {
        let family = family
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty());
        if self.data.settings.font_family == family {
            return;
        }
        self.data.settings.font_family = family;
        set_ui_font_family(self.data.settings.font_family.as_deref());
        let dark = self.is_dark();
        apply_theme(dark, cx);
        self.commit(cx);
    }

    /// 导入字体文件、注册到文本系统并立即启用。返回字体族名。
    pub fn import_font(&mut self, source: PathBuf, cx: &mut Context<Self>) -> Result<String, String> {
        let font = fonts::import_font(cx, &self.fonts_dir.clone(), &source)?;
        let family = font.family.clone();
        if !self
            .uploaded_fonts
            .iter()
            .any(|existing| existing.family == font.family && existing.file_name == font.file_name)
        {
            self.uploaded_fonts.push(font);
        }
        self.data.settings.font_family = Some(family.clone());
        set_ui_font_family(Some(&family));
        let dark = self.is_dark();
        apply_theme(dark, cx);
        self.commit(cx);
        Ok(family)
    }

    /// 开启或关闭开机自启。失败时返回错误信息，不修改已保存的设置。
    pub fn set_autostart(&mut self, enabled: bool, cx: &mut Context<Self>) -> Result<(), String> {
        autostart::set_enabled(enabled)?;
        if self.data.settings.autostart != enabled {
            self.data.settings.autostart = enabled;
            self.commit(cx);
        }
        Ok(())
    }

    /// 某项全局快捷键当前生效的组合（未自定义时为默认值）。
    pub fn hotkey(&self, action: HotkeyAction) -> Hotkey {
        let stored = match action {
            HotkeyAction::OpenMain => self.data.settings.hotkey_open_main.as_deref(),
            HotkeyAction::NewNote => self.data.settings.hotkey_new_note.as_deref(),
        };
        stored
            .and_then(Hotkey::parse)
            .unwrap_or_else(|| action.default_hotkey())
    }

    /// 两款全局快捷键当前生效的组合。
    pub fn hotkeys(&self) -> (Hotkey, Hotkey) {
        (
            self.hotkey(HotkeyAction::OpenMain),
            self.hotkey(HotkeyAction::NewNote),
        )
    }

    /// 修改某项全局快捷键：先请求热键线程重新注册，成功后再写入设置。
    pub fn set_hotkey(
        &mut self,
        action: HotkeyAction,
        hotkey: Hotkey,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !hotkey.is_valid() {
            return Err("快捷键至少需要 Ctrl、Alt 或 Win 中的一个修饰键。".to_string());
        }
        let other_action = match action {
            HotkeyAction::OpenMain => HotkeyAction::NewNote,
            HotkeyAction::NewNote => HotkeyAction::OpenMain,
        };
        if hotkey == self.hotkey(action) {
            return Ok(());
        }
        if hotkey == self.hotkey(other_action) {
            return Err(format!(
                "{hotkey} 已用于「{}」，请换一个组合。",
                other_action.label()
            ));
        }

        let (mut open_main, mut new_note) = self.hotkeys();
        match action {
            HotkeyAction::OpenMain => open_main = hotkey,
            HotkeyAction::NewNote => new_note = hotkey,
        }
        crate::hotkeys::rebind(open_main, new_note)?;

        let value = Some(hotkey.to_string());
        match action {
            HotkeyAction::OpenMain => self.data.settings.hotkey_open_main = value,
            HotkeyAction::NewNote => self.data.settings.hotkey_new_note = value,
        }
        self.commit(cx);
        Ok(())
    }

    /// 把两项全局快捷键恢复为默认值（Alt+S 打开主窗口、Alt+N 新建便签）。
    pub fn reset_hotkeys(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let open_main = HotkeyAction::OpenMain.default_hotkey();
        let new_note = HotkeyAction::NewNote.default_hotkey();
        if self.hotkeys() == (open_main, new_note) {
            return Ok(());
        }
        crate::hotkeys::rebind(open_main, new_note)?;
        self.data.settings.hotkey_open_main = None;
        self.data.settings.hotkey_new_note = None;
        self.commit(cx);
        Ok(())
    }

    // ---------- 窗口与启动行为 / 新建便签默认值 / 外观 / 编辑细节 ----------

    /// 修改一项设置并在值确实变化时落库。返回是否发生了变化。
    fn update_settings(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Settings),
    ) -> bool {
        let before = self.data.settings.clone();
        change(&mut self.data.settings);
        if before == self.data.settings {
            return false;
        }
        if before.image_max_height != self.data.settings.image_max_height
            || before.font_family != self.data.settings.font_family
        {
            editor::set_max_image_height(f32::from(self.data.settings.image_max_height));
        }
        self.commit(cx);
        true
    }

    pub fn set_close_action(&mut self, action: CloseAction, cx: &mut Context<Self>) {
        self.update_settings(cx, |settings| settings.close_action = action);
    }

    pub fn set_restore_note_windows(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.update_settings(cx, |settings| settings.restore_note_windows = enabled);
    }

    /// 设置回收站自动清理天数（0 表示不清理），并立即清理一次已过期的便签。
    /// 返回清理掉的便签数量。
    pub fn set_trash_retention_days(&mut self, days: u16, cx: &mut Context<Self>) -> usize {
        let changed = self.update_settings(cx, |settings| settings.trash_retention_days = days);
        if changed {
            self.purge_expired_trash(cx)
        } else {
            0
        }
    }

    /// 按「回收站自动清理」设置删除回收站里超过保留期的便签。返回删除的数量。
    pub fn purge_expired_trash(&mut self, cx: &mut Context<Self>) -> usize {
        let days = self.data.settings.trash_retention_days;
        if days == 0 {
            return 0;
        }
        let cutoff = Local::now() - chrono::Duration::days(i64::from(days));
        let before = self.data.notes.len();
        self.data.notes.retain(|note| {
            if !note.trashed {
                return true;
            }
            let since = note.trashed_at.unwrap_or(note.updated_at);
            since > cutoff
        });
        let removed = before - self.data.notes.len();
        if removed > 0 {
            self.commit(cx);
        }
        removed
    }

    pub fn set_default_color(&mut self, color: Option<NoteColor>, cx: &mut Context<Self>) {
        self.update_settings(cx, |settings| settings.default_color = color);
    }

    /// 设置新建便签的默认分类；传入不在分类列表里的名称或 `None` 表示跟随当前视图。
    pub fn set_default_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        let canonical = category
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .and_then(|name| {
                self.data
                    .categories
                    .iter()
                    .find(|existing| existing.eq_ignore_ascii_case(&name))
                    .cloned()
            });
        self.update_settings(cx, |settings| settings.default_category = canonical);
    }

    pub fn set_default_note_size(&mut self, size: NoteSize, cx: &mut Context<Self>) {
        self.update_settings(cx, |settings| settings.default_note_size = size);
    }

    pub fn set_card_density(&mut self, density: CardDensity, cx: &mut Context<Self>) {
        self.update_settings(cx, |settings| settings.card_density = density);
    }

    /// 设置便签正文里图片的最大显示高度（像素，夹取到 80–800）。
    pub fn set_image_max_height(&mut self, height: u16, cx: &mut Context<Self>) {
        let height = height.clamp(80, 800);
        let changed = self.update_settings(cx, |settings| settings.image_max_height = height);
        if changed {
            cx.notify();
        }
    }

    /// 把所有设置恢复为出厂默认（便签、分类与数据不受影响），快捷键会尝试释放自定义组合。
    pub fn reset_settings(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let hotkey_result = self.reset_hotkeys(cx);
        let autostart = self.data.settings.autostart;
        self.data.settings = Settings {
            autostart,
            ..Settings::default()
        };
        self.data.theme = ThemePref::Light;
        set_ui_font_family(None);
        editor::set_max_image_height(f32::from(self.data.settings.image_max_height));
        let dark = self.is_dark();
        apply_theme(dark, cx);
        self.commit(cx);
        hotkey_result
    }

    // ---------- 数据与备份 ----------

    /// 用 SQLite 在线备份把当前数据库完整写入数据目录 `backups/` 下的新文件。
    pub fn backup_database(&self) -> Result<PathBuf, String> {
        let db = self
            .db
            .as_ref()
            .ok_or_else(|| "数据库不可用，无法备份。".to_string())?;
        let dir = self.data_root.join("backups");
        fs::create_dir_all(&dir).map_err(|err| format!("无法创建备份目录：{err}"))?;
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let mut path = dir.join(format!("qingjian-{stamp}.db"));
        let mut suffix = 2;
        while path.exists() {
            path = dir.join(format!("qingjian-{stamp}-{suffix}.db"));
            suffix += 1;
        }
        db.backup_to(&path)?;
        Ok(path)
    }

    /// 把全部未删除的便签导出为 Markdown 文件夹（在 `parent` 下新建）。
    pub fn export_markdown(&self, parent: &Path) -> Result<(usize, PathBuf), String> {
        backup::export_markdown(&self.data.notes, parent, Local::now())
    }

    /// 把完整数据写成 JSON 备份文件。
    pub fn export_json_backup(&self, path: &Path) -> Result<(), String> {
        backup::export_json(&self.data, path)
    }

    /// 从 JSON 备份合并导入：分类缺失的自动补上，id 已存在的便签跳过不覆盖。
    /// 返回（导入的便签数，跳过的便签数）。
    pub fn import_backup(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(usize, usize), String> {
        let mut incoming = backup::read_json_backup(path)?;
        migrate_legacy_bodies(&mut incoming);
        sanitize_bodies(&mut incoming);

        let mut changed = false;
        for name in &incoming.categories {
            let name = name.trim();
            if name.is_empty() || name == UNCATEGORIZED {
                continue;
            }
            if !self
                .data
                .categories
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(name))
            {
                self.data.categories.push(name.to_string());
                changed = true;
            }
        }

        let mut seen: HashSet<String> = self.data.notes.iter().map(|note| note.id.clone()).collect();
        let mut imported = 0usize;
        let mut skipped = 0usize;
        for mut note in incoming.notes {
            if note.id.trim().is_empty() || seen.contains(&note.id) {
                skipped += 1;
                continue;
            }
            let category = note.category.trim();
            if category.is_empty() || category == UNCATEGORIZED {
                note.category = UNCATEGORIZED.to_string();
            } else {
                let existing = self
                    .data
                    .categories
                    .iter()
                    .find(|item| item.eq_ignore_ascii_case(category))
                    .cloned();
                match existing {
                    Some(name) => note.category = name,
                    None => {
                        self.data.categories.push(category.to_string());
                        note.category = category.to_string();
                    }
                }
            }
            seen.insert(note.id.clone());
            self.data.notes.push(note);
            imported += 1;
            changed = true;
        }
        if changed {
            self.commit(cx);
        }
        Ok((imported, skipped))
    }

    // ---------- 独立便签窗口登记 ----------

    pub fn register_note_window(
        &mut self,
        note_id: &str,
        handle: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.note_windows.insert(note_id.to_string(), handle);
        if !self.data.open_notes.iter().any(|id| id == note_id) {
            self.data.open_notes.push(note_id.to_string());
            self.commit(cx);
        } else {
            cx.notify();
        }
    }

    pub fn unregister_note_window(&mut self, note_id: &str, cx: &mut Context<Self>) {
        let removed_handle = self.note_windows.remove(note_id).is_some();
        let before = self.data.open_notes.len();
        self.data.open_notes.retain(|id| id != note_id);
        if removed_handle || self.data.open_notes.len() != before {
            self.commit(cx);
        }
    }

    pub fn note_window_count(&self) -> usize {
        self.note_windows.len()
    }

    pub fn is_note_window_open(&self, note_id: &str, cx: &App) -> bool {
        let Some(handle) = self.note_windows.get(note_id) else {
            return false;
        };
        cx.windows()
            .iter()
            .any(|window| window.window_id() == handle.window_id())
    }

    /// 若便签已经有独立窗口，则把它带到最前面；否则返回 `false`。
    pub fn focus_note_window(&mut self, note_id: &str, cx: &mut App) -> bool {
        let Some(handle) = self.note_windows.get(note_id).copied() else {
            return false;
        };
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return true;
        }
        self.note_windows.remove(note_id);
        false
    }

    pub fn set_main_window(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        self.main_window = Some(handle);
        cx.notify();
    }

    pub fn main_window_handle(&self) -> Option<AnyWindowHandle> {
        self.main_window
    }

    /// 把主窗口带到最前面；窗口已关闭时清理句柄并返回 `false`。
    pub fn activate_main_window(&mut self, cx: &mut App) -> bool {
        let Some(handle) = self.main_window else {
            return false;
        };
        if handle
            .update(cx, |_, window, _| {
                window.activate_window();
            })
            .is_ok()
        {
            true
        } else {
            self.main_window = None;
            false
        }
    }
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
        env::temp_dir().join(format!("qingjian-store-test-{nanos}")).join(name)
    }

    fn persist(boot: &mut Bootstrap) {
        boot.db.as_mut().expect("数据库应当可用").save(&boot.data).unwrap();
    }

    #[test]
    fn first_run_creates_database_with_example_notes() {
        let dir = temp_dir("first-run");
        let now = Local::now();
        let mut boot = bootstrap(&dir, now);
        assert!(boot.error.is_none());
        assert!(boot.dirty);
        assert_eq!(boot.data.categories, default_categories());
        assert!(!boot.data.notes.is_empty());
        assert!(boot.db.is_some());

        persist(&mut boot);
        assert!(dir.join(DB_FILE).exists());
        let notes_len = boot.data.notes.len();

        // 再次启动：直接读数据库，不需要写回，内容一致。
        let again = bootstrap(&dir, now);
        assert!(!again.dirty);
        assert!(again.error.is_none());
        assert_eq!(again.data.notes.len(), notes_len);
        // 数据库按创建时间排序，和内存里的初始顺序不同，按 id 对照内容。
        for original in &boot.data.notes {
            let loaded = again
                .data
                .notes
                .iter()
                .find(|note| note.id == original.id)
                .expect("每张示例便签都应当读回");
            assert_eq!(loaded.body, original.body);
            assert_eq!(loaded.styles, original.styles);
            assert_eq!(loaded.category, original.category);
        }
        assert_eq!(again.data.categories, default_categories());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_json_is_imported_migrated_and_archived() {
        let dir = temp_dir("legacy-json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(LEGACY_JSON_FILE),
            r##"{"version":1,"theme":"light","notes":[{"id":"n1","title":"旧便签","body":"**加粗** 与 <c:#D9534F>红色</c>\n\n- [ ] 待办\n\n- 列表项","created_at":"2026-12-20T10:00:00+08:00","updated_at":"2026-12-20T10:00:00+08:00"}]}"##,
        )
        .unwrap();

        let now = Local::now();
        let mut boot = bootstrap(&dir, now);
        assert!(boot.dirty, "导入旧数据后需要写入数据库");
        assert_eq!(boot.data.categories, default_categories());
        assert_eq!(boot.data.settings, Settings::default());
        let note = &boot.data.notes[0];
        assert_eq!(note.body, "加粗 与 红色\n\n☐ 待办\n\n• 列表项");
        let bold = note
            .styles
            .iter()
            .find(|span| &note.body[span.start..span.end] == "加粗")
            .unwrap();
        assert!(bold.style.bold);
        let red = note
            .styles
            .iter()
            .find(|span| &note.body[span.start..span.end] == "红色")
            .unwrap();
        assert_eq!(red.style.color, Some(0xD9534F));
        let body = note.body.clone();
        let styles = note.styles.clone();

        // 旧文件已改名留档，避免下次启动重复导入。
        assert!(!dir.join(LEGACY_JSON_FILE).exists());
        assert!(dir.join("notes.migrated.json").exists());

        persist(&mut boot);
        let again = bootstrap(&dir, now);
        assert!(!again.dirty);
        assert_eq!(again.data.notes.len(), 1);
        assert_eq!(again.data.notes[0].body, body);
        assert_eq!(again.data.notes[0].styles, styles);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_legacy_json_is_backed_up_and_seeded() {
        let dir = temp_dir("corrupt-json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(LEGACY_JSON_FILE), b"{ this is not valid json").unwrap();

        let now = Local::now();
        let boot = bootstrap(&dir, now);
        assert!(boot.dirty);
        assert!(boot.error.is_none());
        assert!(!boot.data.notes.is_empty(), "应当回退到示例便签");
        assert!(!dir.join(LEGACY_JSON_FILE).exists(), "损坏文件应当被移走");

        let backups: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.starts_with("notes.corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_geometry_is_persisted_with_the_note() {
        let dir = temp_dir("geometry");
        let now = Local::now();
        let mut boot = bootstrap(&dir, now);
        let geometry = WindowGeometry {
            x: 240.0,
            y: 130.0,
            width: 480.0,
            height: 610.0,
        };
        let id = boot.data.notes[0].id.clone();
        boot.data.notes[0].window = Some(geometry);
        persist(&mut boot);

        let again = bootstrap(&dir, now);
        let loaded = again.data.notes.iter().find(|note| note.id == id).unwrap();
        assert_eq!(loaded.window, Some(geometry));
        let _ = fs::remove_dir_all(&dir);
    }
}
