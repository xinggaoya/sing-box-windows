//! 通过 `ShellExecuteExW("runas")` 提权拉起自身 helper 并等待退出码。

use super::super::model::{describe_helper_exit_code, ERR_UAC_CANCELLED};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE,
    SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

fn to_wide_null(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 按 Windows CreateProcess 规则转义单个命令行参数。
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => {
                backslashes += 1;
            }
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                if backslashes > 0 {
                    out.push_str(&"\\".repeat(backslashes));
                    backslashes = 0;
                }
                out.push(ch);
            }
        }
    }
    if backslashes > 0 {
        out.push_str(&"\\".repeat(backslashes * 2));
    }
    out.push('"');
    out
}

fn build_params_string(args: &[String]) -> String {
    args.iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 同步执行 `ShellExecuteExW("runas")` 并等待进程结束，返回退出码。
pub fn run_elevated_exe_and_wait_sync(exe_path: &str, args: &[String]) -> Result<u32, String> {
    let verb_w = to_wide_null("runas");
    let exe_w = to_wide_null(exe_path);
    let params_w = to_wide_null(&build_params_string(args));

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(exe_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        lpDirectory: PCWSTR::null(),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    // SAFETY:
    // - `verb_w`, `exe_w`, `params_w` 在 `ShellExecuteExW` 调用期间保持存活且以 NUL 结尾。
    // - `info.cbSize` 严格等于 `SHELLEXECUTEINFOW` 大小。
    // - 成功后返回的 `info.hProcess` 若非空，由本函数在读取退出码后立即 `CloseHandle`。
    let launched = unsafe { ShellExecuteExW(&mut info) };
    if let Err(err) = launched {
        if err.code() == ERROR_CANCELLED.to_hresult() {
            return Err(ERR_UAC_CANCELLED.to_string());
        }
        return Err(format!("请求管理员权限启动 helper 失败: {}", err));
    }

    let process = info.hProcess;
    if process.is_invalid() {
        return Err("提权启动 helper 未返回有效进程句柄".to_string());
    }

    let mut exit_code: u32 = 1;
    // SAFETY:
    // - `process` 为 `ShellExecuteExW` 返回的有效进程句柄，此处只做等待和查询退出码，
    //   最后立即 `CloseHandle`。
    let wait_res = unsafe {
        let wait = WaitForSingleObject(process, INFINITE);
        let got_code = GetExitCodeProcess(process, &mut exit_code);
        let _ = CloseHandle(process);
        (wait, got_code)
    };

    if wait_res.1.is_err() {
        return Err("获取提权 helper 退出码失败".to_string());
    }

    Ok(exit_code)
}

/// 异步（在 `spawn_blocking` 中）提权运行自身并等待退出码为 0。
pub async fn run_elevated_self_and_wait(args: &[String]) -> Result<(), String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("获取当前可执行文件路径失败: {}", e))?
        .to_string_lossy()
        .to_string();
    let args_owned = args.to_vec();

    let exit_code =
        tokio::task::spawn_blocking(move || run_elevated_exe_and_wait_sync(&exe_path, &args_owned))
            .await
            .map_err(|e| format!("等待提权 helper 任务失败: {}", e))??;

    if exit_code == 0 {
        Ok(())
    } else {
        Err(describe_helper_exit_code(exit_code))
    }
}
