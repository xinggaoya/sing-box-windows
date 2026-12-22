//! Windows 服务控制管理器（SCM）操作封装，基于 `windows-service` 0.8。

use super::super::model::{
    ARG_SERVICE, SERVICE_DESCRIPTION, SERVICE_DISPLAY_NAME, SERVICE_EXE_NAME,
    SERVICE_INSTALL_DIR_NAME, SERVICE_NAME,
};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl,
    ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState,
    ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

/// 获取受保护的服务安装目录：`%ProgramFiles%\sing-box-windows-launcher`。
pub fn service_install_dir() -> Result<PathBuf, String> {
    // SAFETY:
    // - `SHGetKnownFolderPath` 返回由 COM 分配的 NUL 结尾 UTF-16 字符串指针，
    //   读取完毕后立即通过 `CoTaskMemFree` 释放。
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None)
            .map_err(|e| format!("获取 Program Files 路径失败: {}", e))?;
        let text = raw
            .to_string()
            .map_err(|e| format!("解析 Program Files 路径失败: {}", e));
        CoTaskMemFree(Some(raw.0 as *const core::ffi::c_void));
        Ok(PathBuf::from(text?).join(SERVICE_INSTALL_DIR_NAME))
    }
}

/// 获取受保护的服务可执行文件路径。
pub fn service_exe_path() -> Result<PathBuf, String> {
    Ok(service_install_dir()?.join(SERVICE_EXE_NAME))
}

fn is_service_not_found(err: &windows_service::Error) -> bool {
    matches!(
        err,
        windows_service::Error::Winapi(io_err)
            if io_err.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST.0 as i32)
    )
}

/// 查询服务是否已安装以及是否正在运行（普通用户可读）。
pub fn query_service_state() -> (bool, bool) {
    let Ok(manager) = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
    else {
        return (false, false);
    };
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
        Ok(svc) => svc,
        Err(_) => return (false, false),
    };
    let running = service
        .query_status()
        .map(|s| s.current_state == ServiceState::Running)
        .unwrap_or(false);
    (true, running)
}

fn service_info(exe_path: PathBuf) -> ServiceInfo {
    ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe_path,
        launch_arguments: vec![OsString::from(ARG_SERVICE)],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    }
}

fn apply_description_and_recovery(service: &Service) -> Result<(), String> {
    service
        .set_description(SERVICE_DESCRIPTION)
        .map_err(|e| format!("设置服务描述失败: {}", e))?;

    let actions = ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            },
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            },
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            },
        ]),
    };
    service
        .update_failure_actions(actions)
        .map_err(|e| format!("设置服务失败恢复策略失败: {}", e))
}

/// 若服务已存在，先停止并等待进入 `Stopped`（超时 10 秒）。
pub fn stop_service_if_exists(timeout: Duration) -> Result<bool, String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("连接 SCM 失败: {}", e))?;
    let service = match manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::STOP,
    ) {
        Ok(svc) => svc,
        Err(err) if is_service_not_found(&err) => return Ok(false),
        Err(err) => return Err(format!("打开服务失败: {}", err)),
    };

    let state = service
        .query_status()
        .map_err(|e| format!("查询服务状态失败: {}", e))?
        .current_state;
    if state == ServiceState::Stopped {
        return Ok(true);
    }

    if state != ServiceState::StopPending {
        let _ = service.stop();
    }

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        let cur = service
            .query_status()
            .map_err(|e| format!("查询服务停止状态失败: {}", e))?
            .current_state;
        if cur == ServiceState::Stopped {
            return Ok(true);
        }
    }

    Err("等待服务停止超时".to_string())
}

/// 创建或更新服务配置，并启动服务。
pub fn install_or_update_and_start(exe_path: PathBuf) -> Result<(), String> {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(|e| format!("连接 SCM 失败: {}", e))?;

    let info = service_info(exe_path);
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::DELETE;

    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(svc) => {
            svc.change_config(&info)
                .map_err(|e| format!("更新服务配置失败: {}", e))?;
            svc
        }
        Err(err) if is_service_not_found(&err) => manager
            .create_service(&info, access)
            .map_err(|e| format!("创建服务失败: {}", e))?,
        Err(err) => return Err(format!("打开服务失败: {}", err)),
    };

    apply_description_and_recovery(&service)?;

    let cur_state = service
        .query_status()
        .map_err(|e| format!("查询服务状态失败: {}", e))?
        .current_state;
    if cur_state != ServiceState::Running && cur_state != ServiceState::StartPending {
        service
            .start::<&str>(&[])
            .map_err(|e| format!("启动服务失败: {}", e))?;
    }

    Ok(())
}

/// 停止并删除服务（不存在时视为成功）。
pub fn delete_service_if_exists() -> Result<(), String> {
    let _ = stop_service_if_exists(Duration::from_secs(10));

    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("连接 SCM 失败: {}", e))?;
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::DELETE) {
        Ok(svc) => svc,
        Err(err) if is_service_not_found(&err) => return Ok(()),
        Err(err) => return Err(format!("打开服务用于删除失败: {}", err)),
    };

    service.delete().map_err(|e| format!("删除服务失败: {}", e))
}

/// 服务进程自身调用 `DeleteService`（用于无注册用户时的自卸载）。
pub fn delete_self_service() -> Result<(), String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("连接 SCM 失败: {}", e))?;
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::DELETE) {
        Ok(svc) => svc,
        Err(err) if is_service_not_found(&err) => return Ok(()),
        Err(err) => return Err(format!("打开自身服务用于删除失败: {}", err)),
    };
    service
        .delete()
        .map_err(|e| format!("自卸载删除服务失败: {}", e))
}
