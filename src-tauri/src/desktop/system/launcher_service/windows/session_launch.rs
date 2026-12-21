//! 登录会话枚举、SID 解析、进程去重与 `CreateProcessAsUserW` 拉起 GUI。

use super::super::model::{
    build_gui_command_line, decide_launch, paths_equal_ignore_case, LaunchDecision, LaunchOutcome,
    LAUNCH_WATCH_SECS,
};
use super::{log, registry};
use singbox_core::model::StartupPreferences;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, HANDLE, HLOCAL, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, SetTokenInformation,
    TokenLinkedToken, TokenPrimary, TokenSessionId, TokenUser, TOKEN_ALL_ACCESS, TOKEN_DUPLICATE,
    TOKEN_LINKED_TOKEN, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSActive, WTSEnumerateSessionsW, WTSFreeMemory, WTSQueryUserToken,
    WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW,
};
use windows::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT,
    PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};

fn to_wide_null(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 从给定访问令牌读取用户 SID 字符串。
pub fn token_user_sid(token: HANDLE) -> Result<String, String> {
    let mut required = 0u32;
    // SAFETY: 首次调用传空缓冲区获取所需字节数。
    unsafe {
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut required);
    }
    if required == 0 {
        return Err("获取 TokenUser 缓冲区长度失败".to_string());
    }

    let mut buffer = vec![0u8; required as usize];
    // SAFETY: `buffer` 长度严格等于 `required`，足以容纳 `TOKEN_USER` 及其 SID。
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
            required,
            &mut required,
        )
    };
    if let Err(err) = ok {
        return Err(format!("读取 TokenUser 失败: {}", err));
    }

    // SAFETY: `GetTokenInformation(TokenUser)` 成功后缓冲区起始处为有效的 `TOKEN_USER`。
    let user_sid = unsafe {
        let token_user = &*(buffer.as_ptr() as *const TOKEN_USER);
        token_user.User.Sid
    };

    let mut sid_ptr = PWSTR::null();
    // SAFETY: `ConvertSidToStringSidW` 为 `sid_ptr` 分配内存，读取完毕后用 `LocalFree` 释放。
    unsafe {
        ConvertSidToStringSidW(user_sid, &mut sid_ptr)
            .map_err(|e| format!("转换 SID 为字符串失败: {}", e))?;
        let sid_str = sid_ptr
            .to_string()
            .map_err(|e| format!("解码 SID 字符串失败: {}", e));
        let _ = LocalFree(Some(HLOCAL(sid_ptr.0 as *mut core::ffi::c_void)));
        sid_str
    }
}

/// 读取当前进程用户的 SID 字符串。
pub fn current_user_sid() -> Result<String, String> {
    let mut token = HANDLE::default();
    // SAFETY: 对伪句柄 `GetCurrentProcess()` 只申请 `TOKEN_QUERY`，读取后立即 `CloseHandle`。
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| format!("打开当前进程令牌失败: {}", e))?;
    }
    let res = token_user_sid(token);
    // SAFETY: `token` 为上方成功打开的句柄。
    unsafe {
        let _ = CloseHandle(token);
    }
    res
}

/// 枚举当前所有处于 `WTSActive` 状态的会话 ID。
pub fn active_session_ids() -> Vec<u32> {
    let mut sessions_ptr: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
    let mut count = 0u32;

    // SAFETY: 成功时 `sessions_ptr` 指向 `count` 个 `WTS_SESSION_INFOW`，随后由 `WTSFreeMemory` 释放。
    let ok = unsafe {
        WTSEnumerateSessionsW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            0,
            1,
            &mut sessions_ptr,
            &mut count,
        )
    };
    if ok.is_err() || sessions_ptr.is_null() {
        return Vec::new();
    }

    let mut ids = Vec::new();
    // SAFETY: `sessions_ptr` 有效且包含 `count` 个元素。
    unsafe {
        let slice = std::slice::from_raw_parts(sessions_ptr, count as usize);
        for item in slice {
            if item.State == WTSActive && item.SessionId != 0 {
                ids.push(item.SessionId);
            }
        }
        WTSFreeMemory(sessions_ptr as *mut core::ffi::c_void);
    }
    ids
}

/// 读取 `startup_preferences.json`，失败最多重试 5 次、每次间隔 300 ms。
fn read_preferences_with_retry(path: &str) -> Option<StartupPreferences> {
    for attempt in 0..5 {
        match std::fs::read_to_string(path) {
            Ok(content) => match serde_json::from_str::<StartupPreferences>(&content) {
                Ok(prefs) => return Some(prefs),
                Err(err) => {
                    log::log_line(
                        "WARN",
                        &format!(
                            "解析 startup_preferences.json 失败 (attempt {}): {}",
                            attempt + 1,
                            err
                        ),
                    );
                    return None;
                }
            },
            Err(err) => {
                if attempt == 4 {
                    log::log_line(
                        "WARN",
                        &format!(
                            "读取 startup_preferences.json 失败，使用默认偏好: {} ({})",
                            path, err
                        ),
                    );
                    return None;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
    None
}

/// 检查指定会话中是否已存在同一可执行文件的进程。
pub fn is_exe_running_in_session(session_id: u32, target_exe: &str) -> bool {
    // SAFETY: `CreateToolhelp32Snapshot` 创建进程快照，使用后立即 `CloseHandle`。
    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(h) if !h.is_invalid() => h,
        _ => return false,
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    let mut found = false;
    // SAFETY: 遍历快照中的进程项，对同会话进程查询映像路径并及时关闭句柄。
    unsafe {
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let mut proc_session = 0u32;
                if ProcessIdToSessionId(entry.th32ProcessID, &mut proc_session).is_ok()
                    && proc_session == session_id
                {
                    if let Ok(proc_handle) = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION,
                        false,
                        entry.th32ProcessID,
                    ) {
                        let mut buf = vec![0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(
                            proc_handle,
                            PROCESS_NAME_WIN32,
                            PWSTR(buf.as_mut_ptr()),
                            &mut len,
                        )
                        .is_ok()
                        {
                            let image_path = String::from_utf16_lossy(&buf[..len as usize]);
                            if paths_equal_ignore_case(&image_path, target_exe) {
                                found = true;
                            }
                        }
                        let _ = CloseHandle(proc_handle);
                    }
                }
                if found || Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// 尝试获取用户的关联管理员令牌并转为 Primary Token；失败则返回 `None`（由调用方降级）。
fn try_get_elevated_primary_token(user_token: HANDLE) -> Option<HANDLE> {
    let mut linked = TOKEN_LINKED_TOKEN::default();
    let mut returned = 0u32;
    // SAFETY: `linked` 大小与 `TokenLinkedToken` 匹配；成功返回的 `LinkedToken` 句柄在下方立即关闭。
    let ok = unsafe {
        GetTokenInformation(
            user_token,
            TokenLinkedToken,
            Some(&mut linked as *mut TOKEN_LINKED_TOKEN as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_LINKED_TOKEN>() as u32,
            &mut returned,
        )
    };
    if ok.is_err() || linked.LinkedToken.is_invalid() {
        return None;
    }

    let mut primary = HANDLE::default();
    // SAFETY: 将关联令牌复制为 Primary token 后立即关闭临时的 `LinkedToken`。
    let dup = unsafe {
        let res = DuplicateTokenEx(
            linked.LinkedToken,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        );
        let _ = CloseHandle(linked.LinkedToken);
        res
    };

    if dup.is_ok() && !primary.is_invalid() {
        Some(primary)
    } else {
        None
    }
}

/// 复制普通用户令牌为可用于 `CreateProcessAsUserW` 的 Primary Token。
fn duplicate_primary_token(user_token: HANDLE) -> Option<HANDLE> {
    let mut primary = HANDLE::default();
    // SAFETY: `user_token` 为有效的用户令牌句柄。
    let res = unsafe {
        DuplicateTokenEx(
            user_token,
            TOKEN_ALL_ACCESS | TOKEN_DUPLICATE | TOKEN_QUERY,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        )
    };
    if res.is_ok() && !primary.is_invalid() {
        Some(primary)
    } else {
        None
    }
}

/// 确保复制出的主令牌 `TokenSessionId` 与目标登录会话一致（失败仅记 WARN，不阻断启动）。
fn ensure_token_session_id(launch_token: HANDLE, session_id: u32, sid: &str) {
    let mut current_session = 0u32;
    let mut returned = 0u32;
    // SAFETY: `current_session` 为栈上 `u32`，长度严格匹配 `TokenSessionId`。
    let get_res = unsafe {
        GetTokenInformation(
            launch_token,
            TokenSessionId,
            Some(&mut current_session as *mut u32 as *mut core::ffi::c_void),
            std::mem::size_of::<u32>() as u32,
            &mut returned,
        )
    };
    let before_str = if get_res.is_ok() {
        current_session.to_string()
    } else {
        "unknown".to_string()
    };

    if get_res.is_ok() && current_session == session_id {
        log::log_line(
            "INFO",
            &format!(
                "session={} (sid={}) token_session_before={} token_session_after={}",
                session_id, sid, before_str, current_session
            ),
        );
        return;
    }

    // SAFETY: `session_id` 为栈上 `u32`，长度严格等于 4 字节，符合 `SetTokenInformation(TokenSessionId)`。
    let set_res = unsafe {
        SetTokenInformation(
            launch_token,
            TokenSessionId,
            &session_id as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    match set_res {
        Ok(()) => log::log_line(
            "INFO",
            &format!(
                "session={} (sid={}) token_session_before={} token_session_after={}",
                session_id, sid, before_str, session_id
            ),
        ),
        Err(err) => log::log_line(
            "WARN",
            &format!(
                "session={} (sid={}) SetTokenInformation(TokenSessionId) 失败 (before={}): {}",
                session_id, sid, before_str, err
            ),
        ),
    }
}

/// 为指定登录会话执行一次 GUI 拉起，并在 `LAUNCH_WATCH_SECS` 内观察其存活状态。
pub fn launch_for_session(session_id: u32) -> LaunchOutcome {
    let mut user_token = HANDLE::default();
    // SAFETY: 仅在 LocalSystem 服务进程中调用 `WTSQueryUserToken`，成功后用 `CloseHandle` 释放。
    if let Err(err) = unsafe { WTSQueryUserToken(session_id, &mut user_token) } {
        log::log_line(
            "WARN",
            &format!("WTSQueryUserToken(session={}) 失败: {}", session_id, err),
        );
        return LaunchOutcome::Failed;
    }

    let sid = match token_user_sid(user_token) {
        Ok(sid) => sid,
        Err(err) => {
            log::log_line(
                "WARN",
                &format!("session={} 获取 SID 失败: {}", session_id, err),
            );
            unsafe {
                let _ = CloseHandle(user_token);
            }
            return LaunchOutcome::Failed;
        }
    };

    let Some(entry) = registry::read_user_entry(&sid) else {
        log::log_line(
            "INFO",
            &format!(
                "session={} (sid={}) 未注册启动器服务，跳过",
                session_id, sid
            ),
        );
        unsafe {
            let _ = CloseHandle(user_token);
        }
        return LaunchOutcome::Skipped;
    };

    let prefs = read_preferences_with_retry(&entry.preferences_path);
    let exe_exists = Path::new(&entry.exe_path).exists();
    let already_running = exe_exists && is_exe_running_in_session(session_id, &entry.exe_path);

    let elevated = match decide_launch(true, prefs.as_ref(), exe_exists, already_running) {
        LaunchDecision::Skip(reason) => {
            log::log_line(
                "INFO",
                &format!("session={} (sid={}) 跳过拉起: {}", session_id, sid, reason),
            );
            unsafe {
                let _ = CloseHandle(user_token);
            }
            return LaunchOutcome::Skipped;
        }
        LaunchDecision::Launch { elevated } => elevated,
    };

    let (launch_token, owns_launch_token, actual_elevated) = if elevated {
        match try_get_elevated_primary_token(user_token) {
            Some(tok) => (tok, true, true),
            None => {
                log::log_line(
                    "WARN",
                    &format!(
                        "session={} (sid={}) 无法获取关联管理员令牌（可能为标准用户），降级为普通权限拉起",
                        session_id, sid
                    ),
                );
                match duplicate_primary_token(user_token) {
                    Some(tok) => (tok, true, false),
                    None => (user_token, false, false),
                }
            }
        }
    } else {
        match duplicate_primary_token(user_token) {
            Some(tok) => (tok, true, false),
            None => (user_token, false, false),
        }
    };

    if owns_launch_token {
        ensure_token_session_id(launch_token, session_id, &sid);
    }

    let mut env_block: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: `CreateEnvironmentBlock` 基于有效令牌创建环境块，退出前用 `DestroyEnvironmentBlock` 释放。
    let env_ok = unsafe { CreateEnvironmentBlock(&mut env_block, Some(launch_token), false) };
    let env_ptr = if env_ok.is_ok() && !env_block.is_null() {
        Some(env_block as *const core::ffi::c_void)
    } else {
        None
    };

    let exe_w = to_wide_null(&entry.exe_path);
    let mut cmd_w = to_wide_null(&build_gui_command_line(&entry.exe_path));
    let mut desktop_w = to_wide_null(r"winsta0\default");
    let cwd_str = Path::new(&entry.exe_path)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let cwd_w = if cwd_str.is_empty() {
        None
    } else {
        Some(to_wide_null(&cwd_str))
    };

    let startup_info = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop_w.as_mut_ptr()),
        ..Default::default()
    };
    let mut proc_info = PROCESS_INFORMATION::default();

    // SAFETY:
    // - 所有宽字符串缓冲区在调用期间保持存活且以 NUL 结尾。
    // - `cmd_w` 为可变缓冲区（符合 `CreateProcessAsUserW` 要求）。
    // - 成功后先关闭 `hThread`，观察完毕后再关闭 `hProcess`。
    let spawn_res = unsafe {
        CreateProcessAsUserW(
            Some(launch_token),
            PCWSTR(exe_w.as_ptr()),
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            env_ptr,
            cwd_w
                .as_ref()
                .map(|w| PCWSTR(w.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            &startup_info,
            &mut proc_info,
        )
    };

    let mut outcome = LaunchOutcome::Failed;
    match spawn_res {
        Ok(()) => {
            let pid = proc_info.dwProcessId;
            log::log_line(
                "INFO",
                &format!(
                    "session={} (sid={}) 已拉起 GUI pid={} elevated={} exe={}",
                    session_id, sid, pid, actual_elevated, entry.exe_path
                ),
            );
            // 先释放环境块和令牌句柄，避免在 60s 观察窗口内长期持有。
            unsafe {
                let _ = CloseHandle(proc_info.hThread);
                if !env_block.is_null() {
                    let _ = DestroyEnvironmentBlock(env_block);
                }
                if owns_launch_token {
                    let _ = CloseHandle(launch_token);
                }
                let _ = CloseHandle(user_token);
            }

            // SAFETY: `proc_info.hProcess` 为上方成功返回的有效进程句柄，观察结束前必定关闭。
            let wait_res = unsafe {
                WaitForSingleObject(proc_info.hProcess, (LAUNCH_WATCH_SECS * 1000) as u32)
            };
            if wait_res == WAIT_OBJECT_0 {
                let mut exit_code = 0u32;
                // SAFETY: 进程已退出，读取退出码。
                let got_code = unsafe { GetExitCodeProcess(proc_info.hProcess, &mut exit_code) };
                if got_code.is_ok() {
                    log::log_line(
                        "WARN",
                        &format!(
                            "GUI 在 {}s 内退出 pid={} exit_code={} (0x{:08x})",
                            LAUNCH_WATCH_SECS, pid, exit_code, exit_code
                        ),
                    );
                    outcome = LaunchOutcome::ExitedEarly(exit_code);
                } else {
                    log::log_line(
                        "WARN",
                        &format!(
                            "GUI 在 {}s 内退出 pid={}（获取退出码失败）",
                            LAUNCH_WATCH_SECS, pid
                        ),
                    );
                    outcome = LaunchOutcome::ExitedEarly(1);
                }
            } else if wait_res == WAIT_TIMEOUT {
                log::log_line("INFO", &format!("GUI 已稳定运行 pid={}", pid));
                outcome = LaunchOutcome::Running;
            } else {
                log::log_line(
                    "WARN",
                    &format!(
                        "等待 GUI 存活状态返回异常 pid={} wait_res={:?}",
                        pid, wait_res
                    ),
                );
                outcome = LaunchOutcome::Running;
            }
            unsafe {
                let _ = CloseHandle(proc_info.hProcess);
            }
            return outcome;
        }
        Err(err) => {
            log::log_line(
                "ERROR",
                &format!(
                    "session={} (sid={}) CreateProcessAsUserW 失败 (elevated={}): {}",
                    session_id, sid, actual_elevated, err
                ),
            );
        }
    }

    unsafe {
        if !env_block.is_null() {
            let _ = DestroyEnvironmentBlock(env_block);
        }
        if owns_launch_token {
            let _ = CloseHandle(launch_token);
        }
        let _ = CloseHandle(user_token);
    }
    outcome
}
