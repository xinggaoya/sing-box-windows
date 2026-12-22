//! 提权 helper 实现：`--launcher-service-install` 与 `--launcher-service-uninstall`。

use super::super::model::{
    ARG_UNINSTALL, EXIT_BAD_ARGS, EXIT_COPY_FAILED, EXIT_OK, EXIT_OTHER, EXIT_REGISTRY_FAILED,
    EXIT_SCM_FAILED,
};
use super::{elevate, log, registry, scm, session_launch};
use std::fs;
use std::io;
use std::time::Duration;

fn resolve_sid(raw: &str) -> Result<String, String> {
    if raw.eq_ignore_ascii_case("current") {
        session_launch::current_user_sid()
    } else {
        Ok(raw.to_string())
    }
}

/// 安装或更新启动器服务拷贝，并写入 HKLM 注册信息。
pub fn run_install(raw_sid: &str, exe: &str, prefs: &str) -> i32 {
    let sid = match resolve_sid(raw_sid) {
        Ok(s) => s,
        Err(err) => {
            log::log_line("ERROR", &format!("install 解析 SID 失败: {}", err));
            return EXIT_BAD_ARGS;
        }
    };

    let current_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(err) => {
            log::log_line("ERROR", &format!("install 获取 current_exe 失败: {}", err));
            return EXIT_OTHER;
        }
    };

    let install_dir = match scm::service_install_dir() {
        Ok(d) => d,
        Err(err) => {
            log::log_line(
                "ERROR",
                &format!("install 获取 Program Files 目录失败: {}", err),
            );
            return EXIT_OTHER;
        }
    };
    let target_exe = match scm::service_exe_path() {
        Ok(p) => p,
        Err(err) => {
            log::log_line("ERROR", &format!("install 获取目标 exe 路径失败: {}", err));
            return EXIT_OTHER;
        }
    };

    // 覆盖拷贝前先停止已存在的服务，避免文件占用。
    if let Err(err) = scm::stop_service_if_exists(Duration::from_secs(10)) {
        log::log_line("ERROR", &format!("install 停止旧服务失败: {}", err));
        return EXIT_SCM_FAILED;
    }

    if let Err(err) = fs::create_dir_all(&install_dir) {
        log::log_line("ERROR", &format!("install 创建目录失败: {}", err));
        return EXIT_COPY_FAILED;
    }
    if let Err(err) = fs::copy(&current_exe, &target_exe) {
        log::log_line(
            "ERROR",
            &format!(
                "install 拷贝 {:?} -> {:?} 失败: {}",
                current_exe, target_exe, err
            ),
        );
        return EXIT_COPY_FAILED;
    }

    if let Err(err) = registry::write_installed_version(env!("CARGO_PKG_VERSION")) {
        log::log_line("ERROR", &format!("install 写入版本失败: {}", err));
        return EXIT_REGISTRY_FAILED;
    }
    let Some(copied_hash) = super::file_sha256_hex(&target_exe) else {
        log::log_line("ERROR", "install 计算目标 exe SHA-256 失败");
        return EXIT_REGISTRY_FAILED;
    };
    if let Err(err) = registry::write_installed_exe_sha256(&copied_hash) {
        log::log_line("ERROR", &format!("install 写入 SHA-256 失败: {}", err));
        return EXIT_REGISTRY_FAILED;
    }
    if let Err(err) = registry::write_user_entry(&sid, exe, prefs) {
        log::log_line("ERROR", &format!("install 写入用户注册失败: {}", err));
        return EXIT_REGISTRY_FAILED;
    }

    if let Err(err) = scm::install_or_update_and_start(target_exe) {
        log::log_line("ERROR", &format!("install 注册/启动服务失败: {}", err));
        return EXIT_SCM_FAILED;
    }

    log::log_line("INFO", &format!("install 完成 sid={} exe={}", sid, exe));
    EXIT_OK
}

/// 注销指定用户；若已无其他注册用户，则删除服务、注册表基键与安装目录。
pub fn run_uninstall(raw_sid: &str, if_registered: bool) -> i32 {
    let sid = match resolve_sid(raw_sid) {
        Ok(s) => s,
        Err(err) => {
            log::log_line("ERROR", &format!("uninstall 解析 SID 失败: {}", err));
            return EXIT_BAD_ARGS;
        }
    };

    if if_registered {
        if registry::read_user_entry(&sid).is_none() {
            return EXIT_OK;
        }
        if !crate::desktop::system::elevation::is_elevated() {
            let Ok(current_exe) = std::env::current_exe() else {
                return EXIT_OTHER;
            };
            let args = vec![ARG_UNINSTALL.to_string(), "--sid".to_string(), sid];
            return match elevate::run_elevated_exe_and_wait_sync(
                &current_exe.to_string_lossy(),
                &args,
            ) {
                Ok(code) => code as i32,
                Err(err) => {
                    log::log_line("WARN", &format!("uninstall 提权失败: {}", err));
                    EXIT_OTHER
                }
            };
        }
    }

    if let Err(err) = registry::delete_user_entry(&sid) {
        log::log_line("ERROR", &format!("uninstall 删除用户注册失败: {}", err));
        return EXIT_REGISTRY_FAILED;
    }

    if !registry::has_any_user_entries() {
        if let Err(err) = scm::delete_service_if_exists() {
            log::log_line("ERROR", &format!("uninstall 删除服务失败: {}", err));
            return EXIT_SCM_FAILED;
        }
        if let Err(err) = registry::delete_base_key() {
            log::log_line("ERROR", &format!("uninstall 删除注册表基键失败: {}", err));
            return EXIT_REGISTRY_FAILED;
        }
        if let Ok(dir) = scm::service_install_dir() {
            let mut last_err = None;
            for attempt in 0..10 {
                match fs::remove_dir_all(&dir) {
                    Ok(()) => {
                        last_err = None;
                        break;
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        last_err = None;
                        break;
                    }
                    Err(err) => {
                        last_err = Some(err);
                        if attempt < 9 {
                            std::thread::sleep(Duration::from_millis(300));
                        }
                    }
                }
            }
            if let Some(err) = last_err {
                log::log_line(
                    "WARN",
                    &format!(
                        "uninstall 立即删除目录 {:?} 失败，启动后台延迟清理: {}",
                        dir, err
                    ),
                );
                super::spawn_delayed_dir_cleanup(&dir, 3);
            }
        }
    }

    log::log_line("INFO", &format!("uninstall 完成 sid={}", sid));
    EXIT_OK
}
