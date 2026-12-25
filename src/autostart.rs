//! 开机自启：通过当前用户注册表的 Run 项实现，不需要管理员权限。
//!
//! 自启命令行会带上 `--silent` 参数：登录系统后静默启动，只在托盘创建图标，
//! 不打开主窗口或便签窗口。非 Windows 平台暂不支持，调用时会返回明确的错误信息。

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// 沿用旧版注册表值名，保证已开启开机自启的用户升级后不会出现重复启动项。
const VALUE_NAME: &str = "Qingjian";
/// 开机自启时传入的静默启动参数。
pub const SILENT_ARG: &str = "--silent";

/// 当前进程是否以静默方式启动（开机自启传入的 `--silent`）。
pub fn launched_silently() -> bool {
    std::env::args().skip(1).any(|arg| is_silent_arg(&arg))
}

/// 判断单个命令行参数是否为静默启动标记。
pub fn is_silent_arg(arg: &str) -> bool {
    arg == SILENT_ARG
}

/// 生成写入注册表的开机自启命令行：带引号的程序路径 + `--silent`。
pub fn startup_command(program: &str) -> String {
    format!("\"{program}\" {SILENT_ARG}")
}

/// 兼容旧版已经写入的自启项：如果开机自启已开启但命令里没有 `--silent`，
/// 用当前程序路径重写一次，让它升级后也改为静默启动到托盘。
pub fn upgrade_startup_command() {
    #[cfg(target_os = "windows")]
    {
        if let Ok(output) = command("reg", &["query", RUN_KEY, "/v", VALUE_NAME]) {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                if text.contains(VALUE_NAME) && !text.contains(SILENT_ARG) {
                    let _ = set_enabled(true);
                }
            }
        }
    }
}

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
            let value = startup_command(&exe.display().to_string());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_runs_silently() {
        let command = startup_command(r"C:\Program Files\小纸条\xiaozhitiao.exe");
        assert_eq!(
            command,
            r#""C:\Program Files\小纸条\xiaozhitiao.exe" --silent"#
        );
        assert!(command.ends_with(SILENT_ARG));
    }

    #[test]
    fn only_exact_silent_flag_triggers_silent_launch() {
        assert!(is_silent_arg("--silent"));
        assert!(!is_silent_arg("--silent=1"));
        assert!(!is_silent_arg("silent"));
        assert!(!is_silent_arg("--minimized"));
    }
}
