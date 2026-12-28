//! 小纸条的领域模型：便签、纸色、筛选、排序与纯函数查询。
//!
//! 这一层不依赖 GPUI，便于单元测试，也让存储与界面保持解耦。

use chrono::{DateTime, Datelike, Local, Timelike, Weekday};
use serde::{Deserialize, Serialize};

use crate::richtext;

/// 便签的 `category` 字段保存为字符串，分类列表由存储层维护，支持自定义。
pub const UNTITLED: &str = "无标题便签";

/// 八种纸张颜色。每种颜色在明暗主题下都有独立的纸张、墨色与强调色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteColor {
    Cream,
    Peach,
    Rose,
    Lavender,
    Sky,
    Mint,
    Lemon,
    Stone,
}

impl Default for NoteColor {
    fn default() -> Self {
        Self::Cream
    }
}

impl NoteColor {
    pub const ALL: [NoteColor; 8] = [
        Self::Cream,
        Self::Peach,
        Self::Rose,
        Self::Lavender,
        Self::Sky,
        Self::Mint,
        Self::Lemon,
        Self::Stone,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cream => "奶油",
            Self::Peach => "蜜桃",
            Self::Rose => "蔷薇",
            Self::Lavender => "薰衣草",
            Self::Sky => "晴空",
            Self::Mint => "薄荷",
            Self::Lemon => "柠檬",
            Self::Stone => "石灰",
        }
    }

    /// 为新建便签随机挑选一种纸张颜色。
    pub fn random() -> Self {
        let byte = uuid::Uuid::new_v4().into_bytes()[0] as usize;
        Self::ALL[byte % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePref {
    #[default]
    Light,
    Dark,
    /// 跟随 Windows 系统的浅色 / 深色模式。
    System,
}

impl ThemePref {}

/// 关闭主窗口时的行为。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloseAction {
    /// 关闭主窗口（没有便签窗口时程序随之退出）。
    #[default]
    Exit,
    /// 把主窗口隐藏到系统托盘，程序继续在后台运行，可从托盘图标或 Alt + S 唤回。
    Minimize,
}

impl CloseAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Exit => "关闭并退出",
            Self::Minimize => "最小化至托盘",
        }
    }
}

/// 新建便签窗口的默认尺寸。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoteSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl NoteSize {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "小",
            Self::Medium => "中",
            Self::Large => "大",
        }
    }

    /// 宽高（逻辑像素）。
    pub fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Small => (350.0, 470.0),
            Self::Medium => (400.0, 550.0),
            Self::Large => (470.0, 660.0),
        }
    }
}

/// 便签列表的卡片密度。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CardDensity {
    #[default]
    Comfortable,
    Compact,
}

impl CardDensity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Comfortable => "舒适",
            Self::Compact => "紧凑",
        }
    }
}

/// 便签独立窗口上次的位置与大小（逻辑像素）。下次打开时恢复原来的尺寸和位置。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 便签里某一条待办的定时提醒。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Reminder {
    pub id: String,
    /// 对应的待办文字（去掉行首复选框前缀后的内容）。
    pub text: String,
    /// 提醒时间。
    pub at: DateTime<Local>,
    /// 是否已经提醒过，避免重启后重复弹通知。
    #[serde(default)]
    pub fired: bool,
}

/// 一张便签。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Note {
    pub id: String,
    pub title: String,
    /// 正文纯文本（块级格式用行首前缀字符表示，见 `richtext` 模块）。
    #[serde(default)]
    pub body: String,
    /// 正文的内联样式区间（加粗、颜色、链接等），与 `body` 的字节偏移对应。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<richtext::StyleSpan>,
    #[serde(default)]
    pub color: NoteColor,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub trashed: bool,
    /// 是否已加锁：标题保留，正文、图片与摘要需输入便签锁 PIN 才能查看。
    #[serde(default)]
    pub locked: bool,
    /// 手动排序时的次序（越小越靠前）。
    #[serde(default)]
    pub manual_order: i64,
    /// 待办提醒列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reminders: Vec<Reminder>,
    pub created_at: DateTime<Local>,
    pub updated_at: DateTime<Local>,
    #[serde(default)]
    pub trashed_at: Option<DateTime<Local>>,
    /// 上次关闭这张便签窗口时的位置与尺寸；从未打开过时为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowGeometry>,
}

fn default_category() -> String {
    "随记".to_string()
}

impl Note {
    pub fn new(color: NoteColor, category: impl Into<String>) -> Self {
        let now = Local::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            body: String::new(),
            styles: Vec::new(),
            color,
            category: category.into(),
            pinned: false,
            favorite: false,
            archived: false,
            trashed: false,
            locked: false,
            manual_order: 0,
            reminders: Vec::new(),
            created_at: now,
            updated_at: now,
            trashed_at: None,
            window: None,
        }
    }

    /// 列表中展示的标题；空白标题回退为「无标题便签」。
    pub fn display_title(&self) -> &str {
        let trimmed = self.title.trim();
        if trimmed.is_empty() {
            UNTITLED
        } else {
            trimmed
        }
    }

    #[cfg(test)]
    pub fn is_blank(&self) -> bool {
        self.title.trim().is_empty() && self.body.trim().is_empty()
    }

    /// 把正文压成单行摘要，供列表卡片使用。富文本标记会被去掉。
    pub fn snippet(&self, max_chars: usize) -> String {
        let plain = richtext::plain_text(&self.body);
        let mut out = String::new();
        let mut count = 0usize;
        let mut last_was_space = true;
        let mut truncated = false;

        for ch in plain.chars() {
            if ch.is_whitespace() {
                if !last_was_space && count > 0 {
                    out.push(' ');
                    count += 1;
                    last_was_space = true;
                }
                continue;
            }
            if count >= max_chars {
                truncated = true;
                break;
            }
            out.push(ch);
            count += 1;
            last_was_space = false;
        }

        let mut result = out.trim_end().to_string();
        if truncated {
            result.push('…');
        }
        result
    }

    /// 标题与正文合计的字数（正文按去掉富文本标记后的文字统计）。
    pub fn word_count(&self) -> usize {
        count_words(&self.title) + count_words(&richtext::plain_text(&self.body))
    }
}

/// 侧边栏与筛选状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Pinned,
    Favorite,
    Archived,
    Trash,
    Category(String),
}

impl Filter {
    pub fn title(&self) -> String {
        match self {
            Self::All => "全部便签".to_string(),
            Self::Pinned => "置顶".to_string(),
            Self::Favorite => "收藏".to_string(),
            Self::Archived => "归档".to_string(),
            Self::Trash => "回收站".to_string(),
            Self::Category(name) => name.clone(),
        }
    }

    pub fn subtitle(&self) -> String {
        match self {
            Self::All => "所有正在使用的便签，按自己的节奏记录".to_string(),
            Self::Pinned => "置顶的便签会一直排在列表最前面".to_string(),
            Self::Favorite => "被你收藏的便签，值得反复看看".to_string(),
            Self::Archived => "暂时收起来的便签，随时可以取消归档".to_string(),
            Self::Trash => "删除的便签会先来到这里，可以恢复或彻底删除".to_string(),
            Self::Category(name) => format!("「{name}」分类下的便签"),
        }
    }

    /// 当前筛选是否包含这张便签。
    pub fn matches(&self, note: &Note) -> bool {
        match self {
            Self::All => !note.archived && !note.trashed,
            Self::Pinned => !note.archived && !note.trashed && note.pinned,
            Self::Favorite => !note.archived && !note.trashed && note.favorite,
            Self::Archived => note.archived && !note.trashed,
            Self::Trash => note.trashed,
            Self::Category(name) => {
                !note.archived && !note.trashed && note.category.eq_ignore_ascii_case(name)
            }
        }
    }

    pub fn is_trash(&self) -> bool {
        matches!(self, Self::Trash)
    }
}

/// 列表排序方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    UpdatedDesc,
    CreatedDesc,
    TitleAsc,
    /// 手动排序：由用户拖动卡片决定顺序。
    Manual,
}

impl SortOrder {
    pub const ALL: [SortOrder; 4] = [
        Self::UpdatedDesc,
        Self::CreatedDesc,
        Self::TitleAsc,
        Self::Manual,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::UpdatedDesc => "最近编辑",
            Self::CreatedDesc => "最近创建",
            Self::TitleAsc => "按标题",
            Self::Manual => "手动排序",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub all: usize,
    pub pinned: usize,
    pub favorite: usize,
    pub archived: usize,
    pub trash: usize,
}

impl Counts {
    pub fn category(notes: &[Note], name: &str) -> usize {
        notes
            .iter()
            .filter(|n| !n.archived && !n.trashed && n.category == name)
            .count()
    }

}

pub fn compute_counts(notes: &[Note]) -> Counts {
    let mut counts = Counts::default();
    for note in notes {
        if note.trashed {
            counts.trash += 1;
            continue;
        }
        if note.archived {
            counts.archived += 1;
            continue;
        }
        counts.all += 1;
        if note.pinned {
            counts.pinned += 1;
        }
        if note.favorite {
            counts.favorite += 1;
        }
    }
    counts
}

fn matches_query(note: &Note, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let mut haystack = String::with_capacity(note.title.len() + note.body.len() + 16);
    haystack.push_str(&note.title.to_lowercase());
    haystack.push('\n');
    // 已锁定的便签只按标题、分类与颜色检索，不把正文内容暴露给搜索。
    if !note.locked {
        haystack.push_str(&note.body.to_lowercase());
        haystack.push('\n');
    }
    haystack.push_str(&note.category.to_lowercase());
    haystack.push('\n');
    haystack.push_str(note.color.label());
    terms.iter().all(|term| haystack.contains(term))
}

/// 按筛选、搜索词与排序方式返回可见便签的引用。
///
/// 规则：
/// - 置顶便签始终排在前面（回收站除外）；
/// - 多个搜索词之间是「且」的关系，匹配标题、正文与分类；
/// - 回收站按删除时间倒序排列。
pub fn query_notes<'a>(
    notes: &'a [Note],
    filter: &Filter,
    query: &str,
    sort: SortOrder,
) -> Vec<&'a Note> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .collect();

    let mut result: Vec<&Note> = notes
        .iter()
        .filter(|note| filter.matches(note) && matches_query(note, &terms))
        .collect();

    let is_trash = filter.is_trash();
    result.sort_by(|a, b| {
        if is_trash {
            let a_time = a.trashed_at.unwrap_or(a.updated_at);
            let b_time = b.trashed_at.unwrap_or(b.updated_at);
            return b_time
                .cmp(&a_time)
                .then_with(|| b.updated_at.cmp(&a.updated_at));
        }

        if sort == SortOrder::Manual {
            // 手动排序完全按用户拖出来的次序排列，不再把置顶便签强行提到最前。
            return a
                .manual_order
                .cmp(&b.manual_order)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.id.cmp(&b.id));
        }

        b.pinned.cmp(&a.pinned).then_with(|| match sort {
            SortOrder::Manual => std::cmp::Ordering::Equal,
            SortOrder::UpdatedDesc => b
                .updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
            SortOrder::CreatedDesc => b
                .created_at
                .cmp(&a.created_at)
                .then_with(|| b.updated_at.cmp(&a.updated_at)),
            SortOrder::TitleAsc => a
                .title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| b.updated_at.cmp(&a.updated_at)),
        })
    });

    result
}

/// 字数统计：中日韩字符逐字计数，连续的拉丁字母/数字算作一个词。
pub fn count_words(text: &str) -> usize {
    let mut count = 0usize;
    let mut in_word = false;

    for ch in text.chars() {
        if is_cjk(ch) {
            count += 1;
            in_word = false;
        } else if ch.is_alphanumeric() {
            if !in_word {
                count += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    count
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF   // 日文假名
            | 0x3400..=0x4DBF // 扩展 A
            | 0x4E00..=0x9FFF // 基本汉字
            | 0xAC00..=0xD7AF // 韩文音节
            | 0xF900..=0xFAFF // 兼容汉字
    )
}

fn weekday_cn(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "周一",
        Weekday::Tue => "周二",
        Weekday::Wed => "周三",
        Weekday::Thu => "周四",
        Weekday::Fri => "周五",
        Weekday::Sat => "周六",
        Weekday::Sun => "周日",
    }
}

/// 把时间格式化为适合列表展示的相对时间。
pub fn format_time(t: DateTime<Local>, now: DateTime<Local>) -> String {
    let seconds = (now - t).num_seconds();
    if seconds < 0 {
        // 时钟回拨或未来时间，直接按日期显示。
        return t.format("%-m月%-d日").to_string();
    }
    if seconds < 60 {
        return "刚刚".to_string();
    }
    if seconds < 3600 {
        return format!("{} 分钟前", seconds / 60);
    }

    let day_diff = now.date_naive().signed_duration_since(t.date_naive()).num_days();
    if day_diff == 0 {
        format!("今天 {:02}:{:02}", t.hour(), t.minute())
    } else if day_diff == 1 {
        format!("昨天 {:02}:{:02}", t.hour(), t.minute())
    } else if (2..7).contains(&day_diff) {
        format!("{} {:02}:{:02}", weekday_cn(t.weekday()), t.hour(), t.minute())
    } else if t.year() == now.year() {
        t.format("%-m月%-d日").to_string()
    } else {
        t.format("%Y年%-m月%-d日").to_string()
    }
}

/// 编辑器底部使用的完整时间描述。
pub fn format_edited_at(t: DateTime<Local>, now: DateTime<Local>) -> String {
    let day_diff = now.date_naive().signed_duration_since(t.date_naive()).num_days();
    if day_diff == 0 {
        format!("今天 {:02}:{:02}", t.hour(), t.minute())
    } else if day_diff == 1 {
        format!("昨天 {:02}:{:02}", t.hour(), t.minute())
    } else if t.year() == now.year() {
        format!(
            "{}月{}日 {:02}:{:02}",
            t.month(),
            t.day(),
            t.hour(),
            t.minute()
        )
    } else {
        t.format("%Y年%-m月%-d日").to_string()
    }
}

/// 提醒时间的友好描述（用于提醒面板与卡片标记）。
pub fn format_reminder_at(t: DateTime<Local>, now: DateTime<Local>) -> String {
    let day_diff = now.date_naive().signed_duration_since(t.date_naive()).num_days();
    let clock = format!("{:02}:{:02}", t.hour(), t.minute());
    match day_diff {
        0 => format!("今天 {clock}"),
        -1 => format!("明天 {clock}"),
        -2 => format!("后天 {clock}"),
        1 => format!("昨天 {clock}"),
        _ if t.year() == now.year() => format!("{}月{}日 {clock}", t.month(), t.day()),
        _ => format!("{}年{}月{}日 {clock}", t.year(), t.month(), t.day()),
    }
}

/// 首次启动时的示例便签，让新用户一打开就能理解小纸条的用法。
pub fn seed_notes(now: DateTime<Local>) -> Vec<Note> {
    let make = |title: &str,
                body: &str,
                color: NoteColor,
                category: &str,
                pinned: bool,
                favorite: bool,
                archived: bool,
                hours_ago: i64| {
        // 示例便签用可读的标记写法书写，再转换成正式的纯文本 + 样式区间。
        let (body, styles) = richtext::parse_legacy(body);
        Note {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.to_string(),
            body,
            styles,
            color,
            category: category.to_string(),
            pinned,
            favorite,
            archived,
            trashed: false,
            locked: false,
            manual_order: 0,
            reminders: Vec::new(),
            created_at: now - chrono::Duration::hours(hours_ago + 20),
            updated_at: now - chrono::Duration::hours(hours_ago),
            trashed_at: None,
            window: None,
        }
    };

    vec![
        make(
            "欢迎来到小纸条",
            "**欢迎来到小纸条** —— 写下此刻，贴到桌面。\n\n\
             - [ ] 点击左侧任意便签，在独立的小窗口中打开它\n\
             - [ ] 拖动窗口边缘调整大小，右上角可以置顶或关闭窗口\n\
             - [x] 所有修改都会自动保存在本地，不需要手动保存\n\n\
             试试工具栏：**加粗**、*斜体*、<u>下划线</u>、~~删除线~~、<c:#D9534F>彩色文字</c> 和 <bg:#FFF3B0>荧光笔</bg>。\n\n\
             > 选中文字再点工具栏按钮就能立刻套用格式；编辑区里看到的就是最终排版，也可以直接粘贴图片。\n\n\
             按 Alt + N 随时新建一张便签，按 Alt + S 打开主窗口。更多用法见 [GPUI 官网](https://gpui.rs)。",
            NoteColor::Cream,
            "随记",
            true,
            true,
            false,
            0,
        ),
        make(
            "本周要事",
            "1. 周一上午：和设计组过一遍新首页方案\n\
             2. 周三前：整理第三季度复盘提纲\n\
             3. 周四 15:00：产品例会，带上用户访谈记录\n\
             4. 周五：**把桌面收拾干净，准时下班**",
            NoteColor::Peach,
            "工作",
            true,
            false,
            false,
            2,
        ),
        make(
            "灵感碎片",
            "好的便签不是用来存东西的，而是让重要的东西一直待在眼前。\n\n\
             也许可以做一个「只显示今天」的便签模式：\n\
             每天清晨自动换一张干净的纸，只留下此刻最需要看见的三件事。",
            NoteColor::Lavender,
            "灵感",
            false,
            true,
            false,
            26,
        ),
        make(
            "周末清单",
            "- [ ] 去菜市场买一束洋甘菊\n\
             - [ ] 把阳台的旧书整理进纸箱\n\
             - [x] 试做一次番茄牛腩\n\
             - [ ] 给很久没联系的朋友打个电话\n\
             - [ ] 傍晚去河边走四十分钟",
            NoteColor::Mint,
            "生活",
            false,
            false,
            false,
            49,
        ),
        make(
            "读书摘录",
            "> 我到林中去，是因为我希望谨慎地生活，只面对生活的基本事实。\n\
             > ——《瓦尔登湖》\n\n\
             读后记：把生活删繁就简，留下真正重要的东西。",
            NoteColor::Sky,
            "学习",
            false,
            true,
            false,
            75,
        ),
        make(
            "会议速记",
            "这是一张已经归档的示例便签。\n\n\
             归档不会删除内容，只是让它从日常视野里退到幕后。需要时，在左侧「归档」里可以随时找到它，再点一下「取消归档」就能回到全部便签。",
            NoteColor::Lemon,
            "工作",
            false,
            false,
            true,
            120,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn local(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, h, min, 0).single().unwrap()
    }

    fn sample(id: &str, title: &str, body: &str) -> Note {
        Note {
            id: id.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            styles: Vec::new(),
            color: NoteColor::Cream,
            category: "随记".to_string(),
            pinned: false,
            favorite: false,
            archived: false,
            trashed: false,
            locked: false,
            manual_order: 0,
            reminders: Vec::new(),
            created_at: local(2026, 12, 20, 10, 0),
            updated_at: local(2026, 12, 20, 10, 0),
            trashed_at: None,
            window: None,
        }
    }

    #[test]
    fn count_words_mixes_cjk_and_latin() {
        assert_eq!(count_words("你好 world"), 3);
        assert_eq!(count_words("GPUI Kit 桌面便签"), 6);
        assert_eq!(count_words("hello, world!"), 2);
        assert_eq!(count_words("   "), 0);
        assert_eq!(count_words("2026 年 12 月"), 4);
    }

    #[test]
    fn snippet_collapses_whitespace_and_truncates() {
        let mut note = sample("1", "标题", "第一行\n\n  第二行\t第三行");
        assert_eq!(note.snippet(100), "第一行 第二行 第三行");
        note.body = "一二三四五六七八九十".to_string();
        assert_eq!(note.snippet(4), "一二三四…");
        note.body = String::new();
        assert_eq!(note.snippet(20), "");
    }

    #[test]
    fn display_title_falls_back_when_blank() {
        let mut note = sample("1", "   ", "");
        assert_eq!(note.display_title(), UNTITLED);
        note.title = "  有标题  ".to_string();
        assert_eq!(note.display_title(), "有标题");
    }

    #[test]
    fn filters_are_mutually_consistent() {
        let mut active = sample("a", "活跃", "");
        active.pinned = true;
        active.favorite = true;

        let mut archived = sample("b", "归档", "");
        archived.archived = true;

        let mut trashed = sample("c", "删除", "");
        trashed.trashed = true;

        let mut trashed_archived = sample("d", "归档后删除", "");
        trashed_archived.archived = true;
        trashed_archived.trashed = true;

        let notes = vec![active, archived, trashed, trashed_archived];

        assert_eq!(query_notes(&notes, &Filter::All, "", SortOrder::UpdatedDesc).len(), 1);
        assert_eq!(query_notes(&notes, &Filter::Pinned, "", SortOrder::UpdatedDesc).len(), 1);
        assert_eq!(query_notes(&notes, &Filter::Favorite, "", SortOrder::UpdatedDesc).len(), 1);
        assert_eq!(query_notes(&notes, &Filter::Archived, "", SortOrder::UpdatedDesc).len(), 1);
        assert_eq!(query_notes(&notes, &Filter::Trash, "", SortOrder::UpdatedDesc).len(), 2);

        let counts = compute_counts(&notes);
        assert_eq!(counts.all, 1);
        assert_eq!(counts.pinned, 1);
        assert_eq!(counts.favorite, 1);
        assert_eq!(counts.archived, 1);
        assert_eq!(counts.trash, 2);
    }

    #[test]
    fn category_filter_ignores_archived_and_trashed() {
        let mut work = sample("a", "工作", "");
        work.category = "工作".to_string();

        let mut archived = sample("b", "归档工作", "");
        archived.category = "工作".to_string();
        archived.archived = true;

        let notes = vec![work, archived];
        let by_category = query_notes(
            &notes,
            &Filter::Category("工作".to_string()),
            "",
            SortOrder::UpdatedDesc,
        );
        assert_eq!(by_category.len(), 1);
        assert_eq!(by_category[0].id, "a");
        assert_eq!(Counts::category(&notes, "工作"), 1);
    }

    #[test]
    fn snippet_and_word_count_ignore_markup() {
        let (body, styles) =
            richtext::parse_legacy("**加粗** 与 *斜体*\n\n- [ ] 买 <c:#D9534F>牛奶</c>\n- [x] 写周报\n\n![图](img:a.png)");
        let mut note = sample("1", "标题", &body);
        note.styles = styles;
        assert_eq!(note.snippet(100), "加粗 与 斜体 ☐ 买 牛奶 ☑ 写周报");
        // 标题 2 字 + 正文纯文字（去掉样式、图片标记）。
        assert_eq!(note.word_count(), 2 + count_words("加粗 与 斜体 ☐ 买 牛奶 ☑ 写周报"));
        assert_eq!(richtext::image_count(&note.body), 1);
        assert!(!note.body.contains("**") && !note.body.contains("<c:"));
    }

    #[test]
    fn random_colors_stay_in_palette() {
        for _ in 0..64 {
            assert!(NoteColor::ALL.contains(&NoteColor::random()));
        }
    }

    #[test]
    fn query_matches_multiple_terms_and_sorts_pinned_first() {
        let now = Local::now();
        let mut a = sample("a", "周报", "整理本季度复盘");
        a.updated_at = now;
        let mut b = sample("b", "会议", "周报评审");
        b.updated_at = now - chrono::Duration::hours(1);
        b.pinned = true;
        let mut c = sample("c", "杂记", "没有关键词");
        c.updated_at = now - chrono::Duration::hours(2);

        let notes = vec![a, b, c];
        let result = query_notes(&notes, &Filter::All, "周报 复盘", SortOrder::UpdatedDesc);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].id, "a");

        let all = query_notes(&notes, &Filter::All, "", SortOrder::UpdatedDesc);
        assert_eq!(all[0].id, "b", "pinned note should be first");
        assert_eq!(all[1].id, "a");
    }

    #[test]
    fn title_sort_is_case_insensitive() {
        let mut a = sample("a", "beta", "");
        a.updated_at = local(2026, 12, 20, 10, 0);
        let mut b = sample("b", "Alpha", "");
        b.updated_at = local(2026, 12, 19, 10, 0);
        let notes = vec![a, b];
        let sorted = query_notes(&notes, &Filter::All, "", SortOrder::TitleAsc);
        assert_eq!(sorted[0].id, "b");
    }

    #[test]
    fn trash_is_ordered_by_trashed_time() {
        let mut a = sample("a", "a", "");
        a.trashed = true;
        a.trashed_at = Some(local(2026, 12, 21, 10, 0));
        let mut b = sample("b", "b", "");
        b.trashed = true;
        b.trashed_at = Some(local(2026, 12, 22, 10, 0));
        let notes = vec![a, b];
        let trash = query_notes(&notes, &Filter::Trash, "", SortOrder::UpdatedDesc);
        assert_eq!(trash[0].id, "b");
    }

    #[test]
    fn relative_time_formatting() {
        let now = local(2026, 12, 24, 16, 30);
        assert_eq!(format_time(now - chrono::Duration::seconds(20), now), "刚刚");
        assert_eq!(format_time(now - chrono::Duration::minutes(8), now), "8 分钟前");
        assert_eq!(format_time(local(2026, 12, 24, 9, 5), now), "今天 09:05");
        assert_eq!(format_time(local(2026, 12, 23, 22, 10), now), "昨天 22:10");
        assert_eq!(format_time(local(2026, 12, 22, 8, 0), now), "周二 08:00");
        assert_eq!(format_time(local(2026, 12, 10, 8, 0), now), "12月10日");
        assert_eq!(format_time(local(2025, 12, 10, 8, 0), now), "2025年12月10日");
    }

    #[test]
    fn edited_at_formatting_keeps_clock_time() {
        let now = local(2026, 12, 28, 19, 57);
        assert_eq!(format_edited_at(local(2026, 12, 28, 9, 5), now), "今天 09:05");
        assert_eq!(format_edited_at(local(2026, 12, 27, 22, 10), now), "昨天 22:10");
        assert_eq!(format_edited_at(local(2026, 12, 25, 2, 12), now), "12月25日 02:12");
        assert_eq!(format_edited_at(local(2025, 12, 10, 8, 0), now), "2025年12月10日");
    }

    #[test]
    fn manual_sort_follows_manual_order_without_pinning_override() {
        let mut a = sample("a", "A", "");
        a.manual_order = 3;
        a.pinned = true;
        let mut b = sample("b", "B", "");
        b.manual_order = 1;
        let mut c = sample("c", "C", "");
        c.manual_order = 2;
        let notes = vec![a, b, c];
        let sorted = query_notes(&notes, &Filter::All, "", SortOrder::Manual);
        let ids: Vec<&str> = sorted.iter().map(|note| note.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
        assert_eq!(SortOrder::Manual.label(), "手动排序");
    }

    #[test]
    fn locked_note_hides_body_from_search_but_keeps_title() {
        let mut note = sample("a", "会议纪要", "机密结论");
        let found = query_notes(
            std::slice::from_ref(&note),
            &Filter::All,
            "机密",
            SortOrder::UpdatedDesc,
        );
        assert_eq!(found.len(), 1);
        note.locked = true;
        let hidden = query_notes(
            std::slice::from_ref(&note),
            &Filter::All,
            "机密",
            SortOrder::UpdatedDesc,
        );
        assert!(hidden.is_empty());
        let by_title = query_notes(
            std::slice::from_ref(&note),
            &Filter::All,
            "会议",
            SortOrder::UpdatedDesc,
        );
        assert_eq!(by_title.len(), 1);
    }

    #[test]
    fn reminder_time_formatting() {
        let now = local(2026, 12, 28, 19, 57);
        assert_eq!(format_reminder_at(local(2026, 12, 28, 21, 30), now), "今天 21:30");
        assert_eq!(format_reminder_at(local(2026, 12, 29, 9, 0), now), "明天 09:00");
        assert_eq!(format_reminder_at(local(2026, 12, 30, 9, 0), now), "后天 09:00");
        assert_eq!(format_reminder_at(local(2026, 12, 27, 9, 0), now), "昨天 09:00");
        assert_eq!(format_reminder_at(local(2026, 12, 20, 8, 5), now), "12月20日 08:05");
        assert_eq!(format_reminder_at(local(2027, 1, 2, 9, 0), now), "2027年1月2日 09:00");
    }

    #[test]
    fn seed_data_has_expected_shape() {
        let now = Local::now();
        let notes = seed_notes(now);
        assert_eq!(notes.len(), 6);
        assert_eq!(notes.iter().filter(|n| n.pinned).count(), 2);
        assert_eq!(notes.iter().filter(|n| n.favorite).count(), 3);
        assert_eq!(notes.iter().filter(|n| n.archived).count(), 1);
        assert_eq!(notes.iter().filter(|n| n.trashed).count(), 0);
        assert!(notes.iter().all(|n| !n.is_blank()));
    }

    #[test]
    fn theme_pref_supports_following_system() {
        let json = serde_json::to_string(&ThemePref::System).unwrap();
        assert_eq!(json, "\"system\"");
        assert_eq!(serde_json::from_str::<ThemePref>("\"system\"").unwrap(), ThemePref::System);
        assert_eq!(ThemePref::default(), ThemePref::Light);
    }
}
