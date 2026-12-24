# 小纸条

<p align="left"><img src="assets/logo.png" alt="小纸条 Logo" width="120" /></p>

> 项目仓库：[github.com/xarzhi/LittleNotes](https://github.com/xarzhi/LittleNotes)

一款使用 [GPUI Kit](https://crates.io/crates/gpui-kit)（Rust）构建的桌面便签应用：主窗口只负责浏览与整理，每张便签都可以打开成独立的、可调整大小的窗口；自带所见即所得的富文本工具栏、图片附件、随机纸张配色、自定义分类、完整的设置页（窗口与启动行为 / 新建便签默认值 / 外观与编辑细节 / 全局快捷键 / 数据与备份 / 关于与维护）与可视化的全局快捷键配置。所有便签保存在本地的 SQLite 数据库里，并可一键备份或导出为 Markdown / JSON。

![小纸条 · 浅色主窗口](docs/screenshot-light.png)

| 深色主题 | 设置页 |
| --- | --- |
| ![深色主题](docs/screenshot-dark.png) | ![设置页](docs/screenshot-settings.png) |

| 独立便签窗口 | 图片直接内嵌在正文里 |
| --- | --- |
| ![独立便签窗口：所见即所得的富文本编辑](docs/screenshot-note.png) | ![在便签中粘贴图片](docs/screenshot-image.png) |

## 功能

- **独立便签窗口**：主窗口不再内嵌编辑器。点击任意便签卡片即可为它打开一个独立窗口（默认 400 × 550，可拖拽边缘调整大小）；同一张便签再次点击会激活已打开的窗口，不会重复打开。窗口顶栏左侧显示 Logo 与「小纸条」，紧接着是当前分组标签（只显示这张便签所属的一个分组），点击分组标签会弹出全部分组与「未分类」的选择浮层，选好后即时生效；正文上方不再单列一排分类标签。窗口右上角提供「置顶」（始终显示在其他窗口之上）、「最小化」与「关闭」按钮，标题栏可拖动；三个按钮悬停时都有明显的底色变化与手型指针。**每张便签会记住自己窗口的位置和尺寸**，下次打开时恢复到上次关闭时的样子（如果那块屏幕已不存在，会自动挪回主屏）。
- **随机纸张配色**：每张新便签都会从八种纸张配色（奶油、蜜桃、蔷薇、薰衣草、晴空、薄荷、柠檬、石灰）中随机取一种；浅色 / 深色主题下各有对应的纸张与墨色。
- **所见即所得的富文本编辑**：便签里看到的就是最终排版，不需要预览、也不会出现 `**` 之类的标记符号。工具栏提供加粗、斜体、下划线、删除线、复选框（待办）、无序列表、有序列表、引用、超链接、字体颜色、字体背景色（荧光笔）共 11 个格式按钮，以及 1 个插入图片按钮（每个按钮都配有快捷键，悬停提示里会显示，如 `Ctrl + B` 加粗、`Ctrl + K` 超链接）；工具图标为 19px 大图标，悬停时有明显的底色与手型指针，激活的按钮以强调色实心高亮。字体颜色与字体背景色都改用 GPUI Kit 的 `ColorPicker` 组件：点击工具栏的 `A`（字体颜色）或荧光笔（字体背景色）按钮，会在按钮下方弹出取色浮层（预设色板与自定义颜色），选中即应用到当前选区。选中文字后点击按钮即可套用 / 取消格式；未选中文字时会插入一段带格式的占位文字并自动选中，直接打字即可替换（格式保留，在格式文字末尾接着打字也会延续该格式）。待办在编辑区里就是可点击的复选框（鼠标悬停在复选框上时显示手型指针）；引用画成左侧一条连续竖线加灰色斜体（同一引用块内相邻行之间不断开）；链接显示为蓝色下划线（`Ctrl + 点击` 打开）。在有序列表、无序列表、复选框（待办）或引用行的末尾按回车换行时，新的一行会自动补上同类前缀：有序列表自动递增序号（`1. ` → `2. `），引用自动续上 `> `，空列表项 / 空引用直接再按回车则退出该块。鼠标点击定位光标、拖拽或双击选字、`Ctrl + Z / Ctrl + Y` 撤销重做照常可用。
- **图片**：三种方式把图片放进便签——点击工具栏的「插入图片」按钮从文件选择（PNG / JPG / GIF / WEBP / BMP / SVG / ICO / TIFF）；在便签正文里直接 `Ctrl + V` 粘贴截图或复制的图片；在资源管理器里复制图片文件后在便签里 `Ctrl + V`。图片会复制到数据目录的 `images/`，每张图片独占一行、水平居中，按正文宽度等比缩放并随窗口变大而变大（图片下的描述文字同样居中），藏在背后的标记符号不会露出来，光标会自动落到图片下一行的行首便于继续输入；列表卡片的分类旁会显示「N 张图片」标记，便签页脚也会统计图片数量。图片文件被移走或删除时，原位置会显示「图片不存在或已被移动」的占位提示。
- **便签管理**：新建、置顶、收藏、归档 / 取消归档、移到回收站、从回收站恢复、彻底删除、清空回收站（带确认对话框）。列表卡片右侧只有一个「⋯」按钮，点击展开下拉菜单，收纳这张便签的全部操作（打开便签 / 置顶 / 收藏 / 归档 / 移到回收站；回收站里是恢复便签 / 彻底删除）。
- **搜索与筛选**：标题 / 正文 / 分类实时搜索（多关键词空格分隔，同时满足）；按全部、置顶、收藏、归档、回收站、分类筛选；支持「最近编辑 / 最近创建 / 按标题」三种排序。
- **自定义分类**：侧边栏「分类」右侧的 `+` 可添加自定义分类（最多 16 个字）。分类行右侧默认只显示该分类的便签数量；鼠标悬停在某一分类行上时，数字渐隐、`×` 渐显（约 160 ms 过渡动画），点击 `×` 即可删除该分类（包括默认的「工作 / 生活 / 灵感 / 学习 / 随记」），删除后属于该分类的便签会自动移入「未分类」。
- **设置页**：主窗口左下角的齿轮按钮打开设置页，所有修改即时生效并写入数据库，按功能分为六组：
  - **窗口与启动行为**：开机自启（写入当前用户注册表 `Run` 项，无需管理员权限）；关闭主窗口时的行为（「关闭并退出」或「最小化到任务栏」）；启动时自动恢复上次打开的便签窗口。
  - **新建便签的默认值**：默认纸张配色（随机或指定八种颜色之一）、默认分类（跟随当前视图或指定分类）、新便签窗口大小（小 350 × 470 / 中 400 × 550 / 大 470 × 660；便签窗口打开后仍可拖拽调整并各自记住尺寸）。
  - **外观设置**：主题切换（浅色 / 深色 / 跟随系统，主窗口与所有便签窗口同步切换；跟随系统时每 2 秒检测一次 Windows 应用深浅色设置）；卡片密度（舒适 / 紧凑）；字体切换——右侧是「上传字体文件」按钮（支持 `.ttf / .otf / .ttc`，上传的字体保存在数据目录的 `fonts/` 下并在下次启动时自动加载）和字体下拉框（显示当前字体，展开可选择「默认字体」、已安装的常见系统字体与已上传的字体；默认字体为随程序内置的 **SJcuyuan**（`assets/fonts/three-bold-round.ttf`），无需系统安装或选择）。
  - **编辑细节**：图片最大显示高度上限（小 160 / 中 240 / 大 360 / 超大 480，以默认 550px 高的便签窗口为基准，随窗口高度同比例放大；图片宽度随正文宽度自适应并水平居中，超高长图按上限等比缩小），修改后已打开的便签窗口立即重新排版；另附正文排版的说明。
  - **快捷键设置**：查看并修改「打开主窗口」「新建便签」两项全局快捷键——点击「修改」后直接按下新的组合键（`Esc` 取消）；组合需要包含 `Ctrl`、`Alt` 或 `Win` 之一（可再加 `Shift`），主键支持 `A–Z`、`0–9` 与 `F1–F12`。新组合先向系统注册，成功后才写入设置；被其他程序或系统占用、或与另一项冲突时会提示并保留原快捷键。非默认配置时提供「恢复默认」按钮，修改后立即生效并同步更新设置页显示。
  - **数据与备份**：显示当前数据目录并提供「打开目录」；「备份数据库」在数据目录的 `backups/` 下用 `VACUUM INTO` 在线生成带时间戳的完整 SQLite 快照（`qingjian-YYYYmmdd-HHMMSS.db`）；「导出 Markdown」把全部未删除的便签（跳过回收站）逐张写成带标题、分类、时间与正文的 `.md` 文件放到新建的 `小纸条导出-时间戳/` 文件夹并自动打开；「导出 JSON 备份」把全部便签、分类与设置保存为一个 JSON 文件；「导入 JSON 备份」按便签 `id` 补入不存在的便签与分类，不会覆盖已有内容；回收站自动清理（关闭 / 7 天 / 30 天，按移入回收站的时间计算，启动与修改该设置时执行，默认关闭）。文件对话框在后台线程运行，不会卡住界面。
  - **关于与维护**：应用 Logo、名称、版本号与简介，项目主页入口；「重置全部设置」在确认后把主题、字体、启动行为、快捷键、新建便签默认值、卡片密度、图片高度与备份偏好全部恢复默认（便签、分类与 `open_notes` 等数据不受影响），「退出程序」可直接退出整个应用。
- **全局快捷键**：默认 `Alt + S` 打开（或激活）主窗口，`Alt + N` 新建一张便签并直接打开它的独立窗口——即使小纸条在后台、或所有窗口都已关闭也能使用；组合可在设置页自行修改并持久化保存。若默认组合启动时已被其他程序占用，会自动退回 `Alt + Shift + S` / `Alt + Shift + N`，并在界面提示。
- **本地自动保存**：所有修改即时写入本地 SQLite 数据库（`qingjian.db`，每次只更新发生变化的便签，整批写入在一个事务里完成）；旧的 `notes.json` 会在首次启动时自动导入数据库并改名留档；主窗口标题栏保持简洁（不再显示保存状态与快捷键提示），保存状态显示在窗口左下角与便签页脚，保存失败时会给出提示。

开发调试（`cargo run` 的 debug 构建）使用独立的数据目录 `QingjianDev`，不会与正式安装版（`Qingjian`）共用同一份数据库；也可以用环境变量 `QINGJIAN_DATA_DIR` 指定任意目录。
- **首次启动示例**：内置六张富文本示例便签（含待办、列表、引用、链接、颜色与高亮等演示）。
- **其他细节**：字数统计（忽略图片与引用符号，中文逐字、英文按词）、相对时间显示、空列表 / 空回收站插画、操作结果通知、窗口最小尺寸限制。

## 运行

需要 Rust 工具链（edition 2024，建议 Rust 1.85+）。

```bash
# 开发运行
cargo run

# 发布构建
cargo build --release
# 产物：target/release/xiaozhitiao(.exe)
```

> 如果本地已经缓存了依赖，可以加 `--offline` 离线构建：`cargo build --offline`。

### 打包安装程序（setup.exe）

安装程序由 [Inno Setup](https://jrsoftware.org/) 编译 `installer/xiaozhitiao.iss` 生成。需要本机已安装 Inno Setup 6 或 7（脚本会自动在常见安装位置查找 `ISCC.exe`，也可以用环境变量 `ISCC` 指定完整路径）。

```powershell
# 指定版本号打包：更新 Cargo.toml 的 version → 编译 release → 生成安装程序
scripts\package.cmd 1.2.0

# 不写版本号则沿用 Cargo.toml 当前版本号
scripts\package.cmd

# 只重新生成安装程序，不重新编译 exe
powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Version 1.2.0 -SkipBuild
```

产物为 `dist\LittleNotes-Setup-<版本号>.exe`（约 10 MB）。版本号只接受 `x.y.z` 三段式数字（如 `1.2.0`，命令行带 `v` 前缀会自动去掉），同一版本号会同时写入 exe 的「关于」页与安装程序的版本信息、文件属性。默认按当前用户安装到 `%LOCALAPPDATA%\Programs\小纸条`（无需管理员权限），创建开始菜单快捷方式与可选的桌面快捷方式，并在「应用和功能」中注册卸载项（安装目录下的 `unins000.exe` 可静默卸载，默认保留用户数据目录 `%APPDATA%\Qingjian` 中的便签数据）。

### 指定数据目录

默认数据目录：

| 平台 | 路径 |
| --- | --- |
| Windows | `%APPDATA%\Qingjian\qingjian.db`（用户上传的字体位于 `%APPDATA%\Qingjian\fonts\`，便签图片位于 `%APPDATA%\Qingjian\images\`；默认界面字体内置在 exe 中，不占用数据目录） |
| macOS | `~/Library/Application Support/Qingjian/qingjian.db` |
| Linux | `$XDG_DATA_HOME/qingjian/qingjian.db`（缺省为 `~/.local/share/qingjian/qingjian.db`） |

> 数据目录与数据库文件名沿用了改名前（Qingjian）的路径：这样把软件改名为「小纸条」后，已有的便签、图片、字体和设置都会原样保留，无需迁移。

设置环境变量 `QINGJIAN_DATA_DIR` 可以覆盖数据目录（例如测试时使用独立数据）：

```bash
QINGJIAN_DATA_DIR=./.dev-data cargo run
```

## 快捷键

| 操作 | 快捷键 | 说明 |
| --- | --- | --- |
| 打开 / 激活主窗口 | `Alt + S`（全局，可在设置页修改） | 默认组合启动时被占用会自动改用 `Alt + Shift + S` |
| 新建便签并打开窗口 | `Alt + N`（全局，可在设置页修改） | 默认组合启动时被占用会自动改用 `Alt + Shift + N` |
| 新建便签 | `Ctrl + N` / `⌘ N` | 主窗口内 |
| 聚焦搜索框 | `Ctrl + F` / `⌘ F` | 主窗口内 |
| 切换浅色 / 深色主题 | `Ctrl + Shift + L` / `⌘ ⇧ L` | 主窗口内 |
| 加粗 / 斜体 / 下划线 | `Ctrl + B` / `Ctrl + I` / `Ctrl + U` | 便签窗口内，光标在正文时 |
| 删除线 | `Ctrl + Shift + X` | 便签窗口内 |
| 复选框（待办） | `Ctrl + Shift + T` | 便签窗口内 |
| 无序列表 / 有序列表 | `Ctrl + Shift + L` / `Ctrl + Shift + O` | 便签窗口内 |
| 引用 | `Ctrl + Shift + Q` | 便签窗口内 |
| 超链接 | `Ctrl + K` | 便签窗口内 |
| 字体颜色 / 字体背景色 | `Ctrl + Shift + F` / `Ctrl + Shift + H` | 便签窗口内 |
| 插入图片 | `Ctrl + Shift + I` | 便签窗口内 |

> macOS 下把 `Ctrl` 换成 `⌘`（`Shift` 对应 `⇧`）。工具栏按钮悬停提示里会直接显示对应快捷键。

## 富文本编辑与存储格式

正文在磁盘上保存为一段纯文本 `body` 加上一组样式区间 `styles`（`{ "start": 字节偏移, "end": 字节偏移, "bold"?: true, "italic"?: true, "underline"?: true, "strike"?: true, "link"?: "https://…", "color"?: 0xRRGGBB, "background"?: 0xRRGGBB }`）。编辑区里看不到任何标记符号，但为了让「纯文本 + 样式区间」能完整表达块级格式，正文中少量控制字符另有含义，编辑器会把它们隐藏成真正的排版效果：

| 格式 | 正文里的存法 | 编辑区里的样子 |
| --- | --- | --- |
| 加粗 / 斜体 / 下划线 / 删除线 | `styles` 里的布尔字段 | 直接显示对应字形 |
| 字体颜色 / 背景高亮 | `styles` 里的 `color` / `background` | 直接显示颜色 |
| 超链接 | `styles` 里的 `link` | 蓝色下划线文字（`Ctrl + 点击` 打开） |
| 图片 | 独占一行的 `![描述](img:文件名)`（`img:` 指向数据目录 `images/`，也可写本机文件路径） | 以独立一行居中显示、随窗口尺寸等比缩放的图片，描述文字居中；标记本身隐藏 |
| 待办 | 行首 `☐ ` / `☑ ` | 可点击的复选框（已完成自动加删除线） |
| 无序列表 | 行首 `• ` | 项目符号列表 |
| 有序列表 | 行首 `1. `、`2. ` … | 编号列表 |
| 引用 | 行首 `> ` | 左侧竖线加斜体 |

### SQLite 存储结构

数据目录下的 `qingjian.db` 包含四张表：

| 表 | 内容 |
| --- | --- |
| `notes` | 每张便签一行：`id`（UUID）、`title`、`content`（BLOB，正文 + 样式区间的二进制编码）、`color`、`category_id`（指向 `categories`）、`pinned` / `favorite` / `archived`、`deleted_at`（回收站时间，未删除为 `NULL`）、`created_at` / `updated_at`（Unix 毫秒）、`window_x` / `window_y` / `window_width` / `window_height`（上次窗口的位置与尺寸） |
| `categories` | 分组：`id`、`name`、`position`（侧边栏顺序）、`is_system`（保留的「未分类」为 1，不出现在列表里） |
| `settings` | 主题、界面字体、开机自启、关闭主窗口行为（`close_action`）、启动时恢复便签窗口（`restore_note_windows`）、当前打开的便签 id 列表（`open_notes`，换行分隔）、回收站保留天数（`trash_retention_days`）、新建便签默认值（`default_color` / `default_category` / `default_note_size`）、卡片密度（`card_density`）、图片最大显示高度（`image_max_height`）与全局快捷键（`hotkey_open_main` / `hotkey_new_note`，缺省即默认值）等设置（键值对） |
| `meta` | `schema_version` 结构版本与初始化标记 |

数据目录下的 `backups/` 存放「备份数据库」生成的 SQLite 快照，`fonts/` 与 `images/` 分别存放上传的字体与便签图片附件。

`content` 的二进制格式见 `src/content.rs`：魔数 `QJNT` + 版本号 + 正文（UTF-8）+ 样式区间数组（每段记录起止字节、加粗 / 斜体 / 下划线 / 删除线标志、文字色、背景色与链接）。如果某行的 `content` 不是这种格式但仍是合法 UTF-8，会按没有样式的纯文本读取。

旧的 `notes.json`（v1 标记语法或 v2 的 `body + styles`）会在首次启动时自动导入数据库，原文件改名为 `notes.migrated.json` 留档；损坏的旧文件会改名为 `notes.corrupt-<时间>.json` 备份后重建示例数据。

## 测试

```bash
cargo test --offline
```

共 63 个单元测试，覆盖样式区间增删改与随文本编辑平移、块级前缀切换、待办勾选、旧标记语法迁移、样式区间字符边界整理、正文二进制编码往返与截断 / 乱码容错、图片标记解析与插入、图片导入与路径解析、图片等比缩放 / 居中与随窗口放大、回车自动延续列表 / 待办 / 引用前缀与空项退出、引用竖线在同一引用块内首尾相接、字数统计、摘要截断、搜索 / 筛选 / 排序、相对时间格式化、示例数据、SQLite 读写往返（含窗口位置尺寸、回收站、分组变更与新增设置项）、数据库在线快照备份、Markdown 导出、内置默认字体的族名解析与中文字符覆盖、旧 `notes.json` 自动导入迁移、损坏文件恢复、分类增删、字体解析等。

## 项目结构

```
build.rs          Windows 下把应用图标（assets/icon.ico）以资源 ID 1 嵌入 exe
installer/
└── xiaozhitiao.iss  Inno Setup 安装程序脚本（按版本号接收 /DAppVersion，输出到 dist/）
scripts/
├── package.ps1    打包脚本：更新版本号、cargo build --release、调用 ISCC 生成 setup.exe、输出 SHA256
└── package.cmd    命令行入口：scripts\package.cmd <版本号>
assets/
├── app.rc        图标资源脚本
├── logo.png      应用 Logo 母版：1024×1024、透明圆角
├── logo/         预渲染的多尺寸 Logo（16–256px），标题栏按物理像素就近选用
├── icon.ico      多尺寸 Windows 图标（16–256）
└── fonts/        内置默认界面字体 three-bold-round.ttf（族名 SJcuyuan，编译进 exe）
logo.png          原始 Logo 素材（右下角水印已在裁剪生成 assets/logo.png 时去掉）
src/
├── main.rs        应用入口：初始化 GPUI Kit、注册应用快捷键与全局热键、创建主窗口（release 使用 Windows GUI 子系统，不弹控制台）
├── model.rs       领域模型与纯函数：Note、NoteColor、Filter、SortOrder、查询、字数、时间格式化、示例数据
├── richtext.rs    富文本数据：样式区间格式化 / 平移、块级前缀、待办勾选、图片标记、旧标记语法迁移、纯文本摘要
├── editor.rs      所见即所得排版：按宽度折行、样式绘制、光标与选区、鼠标命中（图片 / 复选框行）
├── content.rs     便签正文的二进制编码 / 解码（数据库 content 列）
├── db.rs          SQLite 持久化：建表、加载、按差异写入 notes / categories / settings（含 `open_notes` 与新设置项）、`VACUUM INTO` 在线备份
├── backup.rs      Markdown 导出、JSON 备份读写、项目主页常量与用系统默认程序打开路径
├── store.rs       NotesStore：启动恢复与旧 JSON 导入、分类 / 设置 / 窗口几何、便签窗口登记与跨窗口共享状态、启动行为、默认值、回收站清理、备份 / 导出 / 导入
├── note_window.rs 独立便签窗口视图：顶栏分组按钮与选择浮层、大图标工具栏、GPUI Kit ColorPicker 字体颜色 / 背景取色、链接面板、自绘编辑区与隐藏输入引擎（回车延续列表 / 待办 / 引用前缀）、置顶 / 最小化 / 关闭
├── app.rs         主窗口：侧边栏（分类行悬停时数量与删除按钮交叉渐隐渐显）、分类管理、便签列表 / 卡片、设置页（窗口与启动 / 新建默认值 / 外观与编辑 / 快捷键 / 数据与备份 / 关于与维护，含字体下拉框）
├── theme.rs       Palette（明暗界面配色）、Paper（八种纸张配色）、字体族全局状态、GPUI Kit 主题同步
├── ui.rs          共享小组件：图标、按钮、Logo、空状态插画
├── fonts.rs       字体解析（ttf-parser）、内置默认字体注册、系统字体目录加载与上传导入
├── images.rs      图片附件：复制到数据目录 images/、剪贴板图片字节导入、图片目标路径解析
├── autostart.rs   开机自启（HKCU Run 注册表项）
├── hotkeys.rs     全局快捷键（Win32 RegisterHotKey + 消息循环线程 + 设置页换绑 / 占用回退）
└── native.rs      平台窗口操作（置顶 SetWindowPos、读取 Windows 系统深浅色设置）
```

## 技术要点

- 使用 `gpui_kit::application().with_assets(AllAssets)` 启动，界面图标来自 GPUI Kit 的 Lucide 图标集。
- 默认界面字体随程序内置：`assets/fonts/three-bold-round.ttf` 通过 `include_bytes!` 编译进 exe，启动时先由 `fonts::register_default_font` 注册进 GPUI 文本系统，`theme::default_ui_font()` 返回其从 name 表解析出的字体族名 `SJcuyuan`（不依赖系统安装或数据目录）；用户在设置页选择其他字体或上传新字体后，`font_family` 才写入 `settings` 覆盖默认值。便签顶栏的分组按钮与设置页的字体下拉框都使用 `Popover` + 自定义 `Selectable` 触发器（`CategoryTrigger` / `FontSelectTrigger`），选中后通过 `PopoverState::dismiss` 收起浮层；便签工具栏按钮使用 `ButtonCustomVariant` 自定义悬停底色并设为手型指针，激活态使用主色实心按钮；顶栏的置顶 / 最小化 / 关闭按钮同样带手型指针与明显的悬停底色，最小化直接调用 GPUI 的 `Window::minimize_window`。
- 字体颜色与字体背景色使用 GPUI Kit 的 `ColorPicker` 组件（`ColorPickerState` + `ColorPickerEvent::Change`）：工具栏图标按钮本身负责样式、提示与开合，组件以 1×1 透明锚点定位在按钮下方弹出；选色后把 `Hsla` 转为 `0xRRGGBB` 写入 `SpanStyle.color` / `SpanStyle.background`。`editor.rs` 绘制时除字形外还会调用 `ShapedLine::paint_background` 绘制行内背景色（GPUI 的 `paint` 不会自动画背景）。
- 在便签正文里按回车时，输入引擎先插入换行再触发 `InputEvent::PressEnter`；窗口检查上一行是否以 `☐ ` / `☑ `/ `• ` / `1. ` / `> ` 开头，由 `richtext::continue_block_on_newline` 生成下一行的同类前缀（有序序号加一），若上一项本来为空则删掉整行以退出该块。引用行绘制左侧竖线时按相邻行是否同属一个引用块拼接，同一块内竖线首尾相接；引用文字使用灰色前景色。
- 应用 Logo 与图标：`build.rs` 用 `embed-resource` 把 `assets/icon.ico` 以资源 ID 1 编进 exe，GPUI 的 Windows 后端创建窗口时会加载该资源作为窗口 / 任务栏图标，资源管理器里看到的 exe 文件图标也来自它；界面里的 Logo 由 `ui::logo_mark` 渲染，不依赖运行时外部文件。`assets/logo.png`（1024×1024）由根目录的 `logo.png` 居中裁剪（避开右下角水印区域）并加圆角得到；`assets/logo/` 下是从母版经 Lanczos 高质量下采样预渲染的一组尺寸档位（16/20/24/…/256px），`logo_mark(显示尺寸, 缩放因子)` 按“显示尺寸 × 缩放因子”就近挑一档纹理，避免 GPU 把大图缩到 20 多像素时发糊。
- 主窗口与所有便签窗口共享同一个 `Entity<NotesStore>`，通过 `cx.observe_in` 驱动界面同步；便签窗口登记在 `store.note_windows` 中，重复打开会激活已有窗口，窗口关闭时自动注销。
- 独立便签窗口使用 `WindowKind::Normal`、`is_resizable: true` 与自定义标题栏；置顶通过 `raw-window-handle` 取出 `HWND` 后调用 `SetWindowPos(HWND_TOPMOST / HWND_NOTOPMOST)` 实现，不依赖额外 crate。
- 富文本采用「自绘所见即所得视图 + 隐藏输入引擎」方案：`Textarea` 以 1×1 像素透明地挂在便签窗口里，只负责接收键盘、输入法与撤销栈；编辑区本身是一个 `canvas`，由 `editor.rs` 按窗口宽度把「纯文本 + 样式区间」排成一行行 `ShapedLine` 绘出加粗、斜体、颜色、高亮、下划线、链接与横线，图片、图片描述和待办复选框则是叠加其上的真实元素（复选框另有带手型指针的顶层点击热区，其余正文由鼠标层统一做命中和选区）。样式区间随每次文本变化按公共前后缀求最小编辑区并平移，覆盖占位文字或被直接改写的区域会保留 / 延续原有样式。
- 图片通过 `Textarea::on_paste` 拦截剪贴板：`ClipboardItem` 中的 `Image`（截图、剪贴板图片，如 BMP）直接保存为数据目录里的图片文件，`ExternalPaths`（资源管理器复制的文件）按图片文件复制，普通文字则继续交给输入框粘贴；正文里用独占一行的 `![描述](img:文件名)` 记录，编辑区解析出实际像素尺寸后按正文宽度与图片高度上限等比缩放（上限随窗口高度同比例变化，小图也会随窗口放大），并在内容区水平居中（受高度限制时左右留白相等），图片缺失时给出占位提示。
- 全局快捷键在独立线程中调用 `RegisterHotKey` 并运行 Win32 消息循环，通过 channel 把动作送回 GPUI 主线程执行；设置页修改快捷键时，界面线程通过内部命令通道请求热键线程注销旧组合并注册新组合（`PostThreadMessageW` 唤醒消息循环，同步等待结果），注册失败会回滚到修改前的组合并把原因返回界面提示。
- 持久化使用 `rusqlite`（`bundled` 特性，自带 SQLite 源码编译，无需系统安装 SQLite），开启 WAL 与外键约束。`Database::save` 把内存数据与上次落库的快照做比较，只对新增 / 修改的便签执行 `INSERT … ON CONFLICT DO UPDATE`、删除已移除的行，整批在一个事务里提交；正文以二进制 BLOB 保存。旧版 `notes.json` 在空库时自动导入并改名留档，v1 标记语法会在导入时转换成「纯文本 + 样式区间」，样式端点若不在字符边界上也会被收拢修正。
- 便签窗口通过 `cx.observe_window_bounds` 监听移动 / 缩放，停顿约 350 ms 或关闭窗口时把位置与尺寸写入该便签的 `window_*` 字段；再次打开时优先按保存的边界恢复，并通过显示器可见区域校验把窗口挪回屏幕内。
- 系统深浅色通过 `RegGetValueW` 读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` 的 `AppsUseLightTheme`（不调用 `reg.exe`），主题设为「跟随系统」时由主循环定时检测并驱动 `apply_theme`。关闭主窗口时通过 `window.on_window_should_close` 拦截：选择「最小化到任务栏」会最小化后返回 `false` 阻止退出；「启动时恢复便签窗口」则把打开的便签 id 持久化在 `settings.open_notes` 中，下次启动自动重新打开。
- 系统文件对话框（选择导出位置 / 保存或选择 JSON 备份 / 上传字体）都在独立后台线程中调用 `rfd`，完成后经 oneshot 回到主线程更新状态并弹通知，避免模态对话框的嵌套消息循环与 GPUI 的 `App` 借用冲突。
- 数据库备份使用 SQLite 的 `VACUUM INTO` 生成独立、一致的单文件快照；JSON 备份复用应用自身的 `AppData` 序列化格式，导入时按便签 `id` 跳过已存在的条目并补齐缺失分类。
