//! 构建脚本：在 Windows 上把应用图标嵌入可执行文件。
//!
//! GPUI 的 Windows 后端会用 `LoadImageW(module, MAKEINTRESOURCE(1), ...)` 读取
//! 资源 ID 为 1 的图标作为窗口与任务栏图标，因此这里把 `assets/icon.ico`
//! （由带圆角的 logo 生成的多尺寸图标）以 ID 1 编译进 exe；同时资源管理器里
//! 看到的 exe 文件图标也来自它。

fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/app.rc");
        println!("cargo:rerun-if-changed=assets/icon.ico");
        if let Err(err) =
            embed_resource::compile("assets/app.rc", embed_resource::NONE).manifest_required()
        {
            panic!("嵌入应用图标失败：{err}");
        }
    }
}
