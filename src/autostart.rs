//! 开机自启：通过当前用户注册表的 Run 项实现，不需要管理员权限。
//!
//! 非 Windows 平台暂不支持，调用时会返回明确的错误信息。

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// 沿用旧版注册表值名，保证已开启开机自启的用户升级后不会出现重复启动项。
const VALUE_NAME: &str = "Qingjian";

#[cfg(target_os = "windows")]
fn command(program: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

/// 当前是否已经开启开机自启。
pub fn is_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        match command("reg", &["query", RUN_KEY, "/v", VALUE_NAME]) {
            Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout).contains(VALUE_NAME),
            _ => false,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// 开启或关闭开机自启。
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if enabled {
            let exe = std::env::current_exe().map_err(|err| format!("无法获取程序路径：{err}"))?;
            let value = format!("\"{}\"", exe.display());
            let output = command(
                "reg",
                &["add", RUN_KEY, "/v", VALUE_NAME, "/t", "REG_SZ", "/d", &value, "/f"],
            )
            .map_err(|err| format!("无法修改开机自启设置：{err}"))?;
            if output.status.success() {
                Ok(())
            } else {
                let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
                Err(if message.is_empty() {
                    "写入开机自启设置失败".to_string()
                } else {
                    message
                })
            }
        } else {
            // 删除一个不存在的值会返回非零状态码，这不算失败。
            let output = command("reg", &["delete", RUN_KEY, "/v", VALUE_NAME, "/f"])
                .map_err(|err| format!("无法修改开机自启设置：{err}"))?;
            if output.status.success() || !is_enabled() {
                Ok(())
            } else {
                let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
                Err(if message.is_empty() {
                    "关闭开机自启失败".to_string()
                } else {
                    message
                })
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Err("当前系统暂不支持一键设置开机自启，请手动将小纸条加入登录启动项。".to_string())
    }
}
