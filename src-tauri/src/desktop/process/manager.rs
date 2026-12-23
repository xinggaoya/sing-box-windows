use super::{ProcessError, Result};
use crate::constants::{messages, paths};
use crate::desktop::utils::proxy_util::disable_system_proxy;
use crate::shared::system::kernel_state::KERNEL_STATE;

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
#[cfg(target_os = "macos")]
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::AppHandle;
use tokio::sync::RwLock;
use tokio::time::{sleep, Duration};
use tracing::{debug, error, info, warn};

const STDERR_TAIL_LIMIT: usize = 200;

/// 由本进程拉起的本地内核，或由 macOS 特权 helper 托管的 TUN 内核会话。
enum ManagedProcess {
    Local(Child),
    #[cfg(target_os = "macos")]
    MacosTun(crate::desktop::system::macos_tun_helper::HelperSession),
}

impl ManagedProcess {
    fn pid(&self) -> u32 {
        match self {
            Self::Local(child) => child.id(),
            #[cfg(target_os = "macos")]
            Self::MacosTun(session) => session.pid(),
        }
    }

    fn is_running(&mut self) -> bool {
        match self {
            Self::Local(child) => matches!(child.try_wait(), Ok(None)),
            #[cfg(target_os = "macos")]
            Self::MacosTun(session) => session.is_running(),
        }
    }

    fn kill(&mut self) -> std::io::Result<()> {
        match self {
            Self::Local(child) => {
                let result = child.kill();
                if result.is_ok() {
                    let _ = child.wait();
                }
                result
            }
            #[cfg(target_os = "macos")]
            Self::MacosTun(session) => session.stop().map_err(std::io::Error::other),
        }
    }

    fn stderr_tail(&self) -> Option<String> {
        match self {
            Self::Local(_) => None,
            #[cfg(target_os = "macos")]
            Self::MacosTun(session) => session.read_stderr_tail(),
        }
    }
}

pub struct ProcessManager {
    process: Arc<RwLock<Option<ManagedProcess>>>,
    stderr_tail: Arc<StdMutex<VecDeque<String>>>,
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessManager {
    pub fn new() -> Self {
        Self {
            process: Arc::new(RwLock::new(None)),
            stderr_tail: Arc::new(StdMutex::new(VecDeque::with_capacity(STDERR_TAIL_LIMIT))),
        }
    }

    fn push_stderr_tail(tail: &Arc<StdMutex<VecDeque<String>>>, line: String) {
        let Ok(mut guard) = tail.lock() else {
            return;
        };

        if guard.len() >= STDERR_TAIL_LIMIT {
            guard.pop_front();
        }
        guard.push_back(line);
    }

    fn clear_stderr_tail(&self) {
        if let Ok(mut guard) = self.stderr_tail.lock() {
            guard.clear();
        }
    }

    fn attach_stderr_drain(&self, child: &mut Child) -> Result<()> {
        let Some(stderr) = child.stderr.take() else {
            return Ok(());
        };

        let tail = Arc::clone(&self.stderr_tail);
        std::thread::Builder::new()
            .name("sing-box-stderr-drain".to_string())
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            debug!(target: "sing_box_stderr", "{}", line);
                            Self::push_stderr_tail(&tail, line);
                        }
                        Err(err) => {
                            Self::push_stderr_tail(
                                &tail,
                                format!("读取 sing-box stderr 失败: {}", err),
                            );
                            break;
                        }
                    }
                }
            })
            .map_err(|e| ProcessError::StartFailed(format!("启动 stderr 读取线程失败: {}", e)))?;

        Ok(())
    }

    fn managed_pid_file() -> std::path::PathBuf {
        paths::get_kernel_work_dir().join(".managed-kernel.pid")
    }

    fn persist_managed_pid(&self, pid: u32) -> std::io::Result<()> {
        let pid_file = Self::managed_pid_file();
        if let Some(parent) = pid_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(pid_file, pid.to_string())
    }

    fn read_managed_pid(&self) -> Option<u32> {
        let pid_file = Self::managed_pid_file();
        let content = std::fs::read_to_string(pid_file).ok()?;
        content.trim().parse::<u32>().ok()
    }

    fn clear_managed_pid(&self) {
        let pid_file = Self::managed_pid_file();
        if let Err(e) = std::fs::remove_file(&pid_file) {
            if e.kind() != std::io::ErrorKind::NotFound {
                warn!("清理托管 PID 文件失败 {:?}: {}", pid_file, e);
            }
        }
    }

    /// 校验 PID 对应的进程名是否为内核可执行文件名。
    ///
    /// 三个平台都需要**阻塞**系统调用（Windows: `tasklist.exe`；Linux: 读
    /// `/proc/<pid>/comm`；macOS: `ps`），而本函数位于 `has_active_managed_kernel_pid`
    /// 的调用链上 —— 后者又是 `is_running()` 的兜底路径，属于最高频命令。
    /// 因此整体放进 `spawn_blocking`，不占用异步运行时的工作线程。
    async fn is_pid_matching_kernel_name(&self, pid: u32, kernel_name: &str) -> bool {
        let kernel_name = kernel_name.to_owned();
        match tokio::task::spawn_blocking(move || {
            Self::is_pid_matching_kernel_name_blocking(pid, &kernel_name)
        })
        .await
        {
            Ok(matched) => matched,
            Err(error) => {
                warn!("校验 PID({}) 进程名时任务异常终止: {}", pid, error);
                // 拿不到结果时按“不匹配”处理：宁可漏清理，也不能误杀用户的内核进程
                false
            }
        }
    }

    /// 阻塞实现：必须在 `spawn_blocking` 内调用。
    fn is_pid_matching_kernel_name_blocking(pid: u32, kernel_name: &str) -> bool {
        #[cfg(target_os = "linux")]
        {
            let comm_path = format!("/proc/{}/comm", pid);
            let comm_match = std::fs::read_to_string(comm_path)
                .ok()
                .is_some_and(|name| name.trim() == kernel_name);
            if comm_match {
                return true;
            }

            let exe_path = format!("/proc/{}/exe", pid);
            if let Ok(target) = std::fs::read_link(&exe_path) {
                return target
                    .file_name()
                    .and_then(|f| f.to_str())
                    .map(|f| f == kernel_name)
                    .unwrap_or(false);
            }

            false
        }

        #[cfg(target_os = "macos")]
        {
            let output = std::process::Command::new("ps")
                .args(["-p", &pid.to_string(), "-o", "comm="])
                .output();
            if let Ok(output) = output {
                if output.status.success() {
                    let comm = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    let cmd_base = Path::new(&comm)
                        .file_name()
                        .and_then(|f| f.to_str())
                        .unwrap_or(comm.as_str());
                    return cmd_base == kernel_name;
                }
            }
            false
        }

        #[cfg(target_os = "windows")]
        {
            let mut cmd = std::process::Command::new("tasklist");
            cmd.args(["/FI", &format!("PID eq {}", pid), "/FO", "CSV", "/NH"]);
            // 统一走平台封装，确保 Windows 下不会弹出瞬时控制台窗口。
            crate::desktop::platform::configure_std_command(&mut cmd);
            let output = cmd.output();

            if let Ok(output) = output {
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    for line in stdout.lines() {
                        let parts: Vec<&str> = line
                            .split('"')
                            .filter(|s| !s.is_empty() && *s != ",")
                            .collect();
                        if let Some(image_name) = parts.first() {
                            return image_name.eq_ignore_ascii_case(kernel_name);
                        }
                    }
                }
            }
            false
        }

        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        {
            let _ = (pid, kernel_name);
            false
        }
    }

    async fn persist_started_process_pid(
        &self,
        child_pid: u32,
        kernel_name: &str,
        tun_enabled: bool,
    ) {
        // macOS TUN 会话由 helper 返回真实内核 PID，直接记录即可（不再有 sudo 包装进程）。
        #[cfg(target_os = "linux")]
        {
            if tun_enabled {
                match self
                    .resolve_linux_managed_kernel_pid(child_pid, kernel_name)
                    .await
                {
                    Some(real_pid) => {
                        if let Err(e) = self.persist_managed_pid(real_pid) {
                            warn!("记录 Linux 托管内核 PID 失败 (pid={}): {}", real_pid, e);
                        } else {
                            info!(
                                "已记录 Linux 托管内核 PID: {} (启动子进程 PID: {})",
                                real_pid, child_pid
                            );
                        }
                    }
                    None => {
                        // sudo 包装进程可能比真实 sing-box 更早退出，此时宁可不记录，也不把错误 PID 写入托管文件。
                        warn!("未能解析 Linux TUN 模式下的真实内核 PID，后续将回退到按进程名清理");
                        self.clear_managed_pid();
                    }
                }
                return;
            }
        }

        #[cfg(not(target_os = "linux"))]
        let _ = tun_enabled;

        let _ = kernel_name;
        if let Err(e) = self.persist_managed_pid(child_pid) {
            warn!("记录托管内核 PID 失败 (pid={}): {}", child_pid, e);
        }
    }

    async fn is_managed_kernel_pid_active(&self, pid: u32, kernel_name: &str) -> bool {
        #[cfg(target_os = "linux")]
        {
            // ⚠️ 不能用 `unwrap_or_else`：那个闭包不是 async，里面无法 `.await`
            // （E0728）——而本分支只在 Linux 编译，Windows / macOS 察觉不到。
            match crate::desktop::platform::list_active_processes_by_name(kernel_name).await {
                Ok(active_pids) => active_pids.contains(&pid),
                Err(err) => {
                    warn!("读取 Linux 活跃内核 PID 失败: {}", err);
                    self.is_pid_matching_kernel_name(pid, kernel_name).await
                }
            }
        }

        #[cfg(not(target_os = "linux"))]
        {
            self.is_pid_matching_kernel_name(pid, kernel_name).await
        }
    }

    async fn try_kill_pid_with_optional_privilege(
        &self,
        app_handle: Option<&AppHandle>,
        pid: u32,
        kernel_name: &str,
    ) -> Result<()> {
        if let Err(err) = kill_process_by_pid(pid) {
            warn!("终止托管内核进程失败 (pid={}): {}", pid, err);
        }

        sleep(Duration::from_millis(250)).await;
        if !self.is_managed_kernel_pid_active(pid, kernel_name).await {
            return Ok(());
        }

        #[cfg(not(target_os = "linux"))]
        let _ = app_handle;

        #[cfg(target_os = "linux")]
        if let Some(app_handle) = app_handle {
            warn!(
                "普通权限终止 PID {} 失败，尝试使用 sudo 继续清理 {}",
                pid, kernel_name
            );
            match crate::desktop::system::sudo_service::kill_process_by_pid_with_saved_password(
                app_handle, pid,
            )
            .await
            {
                Ok(_) => {
                    sleep(Duration::from_millis(250)).await;
                    if !self.is_managed_kernel_pid_active(pid, kernel_name).await {
                        info!("已通过 sudo 终止内核进程 PID: {}", pid);
                        return Ok(());
                    }
                }
                Err(err) => {
                    warn!("使用 sudo 终止 PID {} 失败: {}", pid, err);
                }
            }
        }

        // macOS：旧版本 root 内核（sudo 时代遗留）交给特权 helper 清理；helper 会话内的内核
        // 正常路径由 HelperSession::stop 终止，不会走到这里。
        #[cfg(target_os = "macos")]
        {
            warn!(
                "普通权限终止 PID {} 失败，尝试通过 macOS TUN 辅助服务清理 {}",
                pid, kernel_name
            );
            crate::desktop::system::macos_tun_helper::cleanup_legacy_kernels().await;
            sleep(Duration::from_millis(250)).await;
            if !self.is_managed_kernel_pid_active(pid, kernel_name).await {
                info!("已通过 macOS TUN 辅助服务终止内核进程 PID: {}", pid);
                return Ok(());
            }
        }

        // TUN-07：进程终止不掉必须明确报出来，否则用户只会看到「内核停止失败」。
        warn!("PID {} 在终止后仍处于活跃状态", pid);
        #[cfg(target_os = "macos")]
        let hint = "请重新开启 TUN（重新安装辅助服务）或手动结束该进程后再试";
        #[cfg(not(target_os = "macos"))]
        let hint = "请以管理员身份重启应用后再试";
        Err(ProcessError::PermissionError(format!(
            "内核进程 PID {} 仍在运行（可能以管理员权限启动，当前进程无权限结束它）；{}",
            pid, hint
        )))
    }

    async fn has_active_managed_kernel_pid(&self) -> bool {
        let kernel_name = crate::desktop::platform::get_kernel_executable_name();
        let Some(pid) = self.read_managed_pid() else {
            return false;
        };

        #[cfg(target_os = "linux")]
        {
            match crate::desktop::platform::list_active_processes_by_name(kernel_name).await {
                Ok(active_pids) => {
                    if active_pids.contains(&pid) {
                        return true;
                    }

                    if self.is_pid_matching_kernel_name(pid, kernel_name).await {
                        info!("托管 PID {} 已不是活跃 {} 进程，清理记录", pid, kernel_name);
                    } else {
                        warn!(
                            "托管 PID({}) 与当前活跃内核进程({})不匹配，已清除记录",
                            pid, kernel_name
                        );
                    }
                    self.clear_managed_pid();
                    return false;
                }
                Err(e) => {
                    warn!("读取 Linux 活跃内核 PID 失败: {}", e);
                }
            }
        }

        if self.is_pid_matching_kernel_name(pid, kernel_name).await {
            return true;
        }

        self.clear_managed_pid();
        false
    }

    #[cfg(target_os = "linux")]
    async fn resolve_linux_managed_kernel_pid(
        &self,
        child_pid: u32,
        kernel_name: &str,
    ) -> Option<u32> {
        const RESOLVE_ATTEMPTS: usize = 8;
        const RESOLVE_INTERVAL_MS: u64 = 150;

        for attempt in 1..=RESOLVE_ATTEMPTS {
            match crate::desktop::platform::list_active_processes_by_name(kernel_name).await {
                Ok(active_pids) if active_pids.contains(&child_pid) => {
                    info!("Linux 启动子进程 PID 已切换为真实内核 PID: {}", child_pid);
                    return Some(child_pid);
                }
                Ok(active_pids) if active_pids.len() == 1 => {
                    return active_pids.first().copied();
                }
                Ok(active_pids) if !active_pids.is_empty() => {
                    let selected = active_pids.iter().copied().max();
                    warn!(
                        "第{}次解析真实内核 PID 时检测到多个活跃 {} 进程 {:?}，回退选择最大 PID {:?}",
                        attempt, kernel_name, active_pids, selected
                    );
                    return selected;
                }
                Ok(_) => {
                    debug!(
                        "第{}次解析真实内核 PID 时尚未检测到活跃 {}",
                        attempt, kernel_name
                    );
                }
                Err(e) => {
                    warn!("第{}次解析真实内核 PID 失败: {}", attempt, e);
                }
            }

            sleep(Duration::from_millis(RESOLVE_INTERVAL_MS)).await;
        }

        None
    }

    // 启动进程（带系统环境检查和重试机制）
    // tun_enabled: 是否启用 TUN 模式，在 Linux/macOS 上需要特殊权限提升
    pub async fn start(
        &self,
        app_handle: &AppHandle,
        config_path: &std::path::Path,
        tun_enabled: bool,
    ) -> Result<()> {
        info!("🚀 开始启动内核进程... TUN模式: {}", tun_enabled);

        // 验证配置文件有效性
        self.validate_config(config_path).await?;

        // 先检查本地是否有 sing-box 进程在运行，如果有则先终止。
        // Linux/macOS 的 TUN 进程可能是 root 身份，需要携带 app_handle 走 sudo 回退。
        if let Err(e) = self.kill_existing_processes(Some(app_handle)).await {
            warn!("终止已有sing-box进程失败: {}", e);
        }

        // 检查本实例中是否已经有进程在运行
        let existing = {
            let mut process_guard = self.process.write().await;
            process_guard.take()
        };
        if let Some(mut proc) = existing {
            if proc.is_running() {
                info!("内核已经在运行中，将重新启动");
                let pid = proc.pid();
                if let Err(e) = proc.kill() {
                    warn!("终止现有内核进程失败: {}", e);
                    if let Err(e) = kill_process_by_pid(pid) {
                        error!("强制终止进程失败: {}", e);
                    }
                } else {
                    info!("已终止现有内核进程 (pid={})", pid);
                }
            } else {
                info!("发现已退出的内核进程，清理进程句柄");
            }
            self.clear_managed_pid();
        }

        // 获取内核路径和配置路径
        let kernel_path = paths::get_kernel_path();
        let kernel_work_dir = paths::get_kernel_work_dir();

        // 检查系统环境，特别是在开机自启动时
        self.check_system_environment().await?;
        self.clear_stderr_tail();

        // 多次尝试启动进程
        let max_attempts = 3;
        let mut last_error = ProcessError::StartFailed("未知错误".to_string());

        for attempt in 1..=max_attempts {
            info!("🔧 尝试启动内核进程，第 {}/{} 次", attempt, max_attempts);

            match self
                .try_start_kernel_process(
                    app_handle,
                    &kernel_path,
                    &kernel_work_dir,
                    config_path,
                    tun_enabled,
                )
                .await
            {
                Ok(child) => {
                    let child_pid = child.pid();
                    KERNEL_STATE.update_readiness(|readiness| {
                        readiness.process_spawned = Some(true);
                        readiness.process_alive = true;
                    });
                    // 保存进程句柄（本地子进程或 macOS helper 会话租约）
                    {
                        let mut process_guard = self.process.write().await;
                        *process_guard = Some(child);
                    }
                    self.persist_started_process_pid(
                        child_pid,
                        crate::desktop::platform::get_kernel_executable_name(),
                        tun_enabled,
                    )
                    .await;

                    // 更稳健的启动检查
                    if self.verify_startup().await {
                        info!("✅ 内核进程启动成功并验证通过");
                        return Ok(());
                    } else {
                        KERNEL_STATE.update_readiness(|readiness| {
                            readiness.process_alive = false;
                        });

                        // TUN-05/TUN-06：内核“秒退”最常见的原因就是权限不足
                        // （无法创建 TUN 设备 / 无权改路由表）。
                        // 先读 stderr 再清理，避免丢掉诊断线索。
                        let stderr_tail = self.read_stderr_output().await;
                        let permission_denied = stderr_tail
                            .as_deref()
                            .map(
                                crate::desktop::kernel_service::utils::is_permission_failure_detail,
                            )
                            .unwrap_or(false);

                        last_error = if permission_denied {
                            ProcessError::PermissionError(
                                "内核启动后立即退出，stderr 显示权限不足（创建 TUN 设备或修改路由表需要管理员权限）"
                                    .to_string(),
                            )
                        } else {
                            ProcessError::StartFailed("内核进程启动后验证失败".to_string())
                        };
                        warn!("❌ 第{}次启动后验证失败", attempt);

                        // 清理失败的进程
                        if let Err(e) = self.cleanup_failed_process().await {
                            error!("清理失败进程时出错: {}", e);
                        }

                        // TUN-06：权限类失败重试多少次都一样，直接失败返回
                        if permission_denied {
                            error!("❌ 权限不足，停止重试并以权限错误返回");
                            return Err(last_error);
                        }
                    }
                }
                Err(e) => {
                    KERNEL_STATE.update_readiness(|readiness| {
                        readiness.process_spawned = Some(false);
                        readiness.process_alive = false;
                    });
                    last_error = e;
                    error!("❌ 第{}次启动失败: {}", attempt, last_error);
                }
            }

            // 如果不是最后一次尝试，等待后重试
            if attempt < max_attempts {
                let delay = Duration::from_secs(2 * attempt as u64);
                warn!("⏳ 第{}次启动失败，{}秒后重试...", attempt, delay.as_secs());
                tokio::time::sleep(delay).await;
            }
        }

        Err(last_error)
    }

    // 检查系统环境
    async fn check_system_environment(&self) -> Result<()> {
        info!("🔍 检查系统环境...");

        // 检查内核文件是否可执行
        let kernel_path = paths::get_kernel_path();
        if !kernel_path.exists() {
            return Err(ProcessError::ConfigError(format!(
                "内核文件不存在: {}",
                kernel_path.to_str().unwrap_or("unknown")
            )));
        }

        // 检查工作目录
        let kernel_work_dir = paths::get_kernel_work_dir();
        if !kernel_work_dir.exists() {
            if let Err(e) = tokio::fs::create_dir_all(&kernel_work_dir).await {
                return Err(ProcessError::SystemError(format!(
                    "无法创建工作目录: {}",
                    e
                )));
            }
        }

        info!("✅ 系统环境检查完成");
        Ok(())
    }

    // 尝试启动内核进程
    // tun_enabled 参数用于在 Linux/macOS 上启用 TUN 时进行权限提升
    async fn try_start_kernel_process(
        &self,
        app_handle: &AppHandle,
        kernel_path: &std::path::Path,
        kernel_work_dir: &std::path::Path,
        config_path: &std::path::Path,
        tun_enabled: bool,
    ) -> Result<ManagedProcess> {
        let kernel_str = kernel_path
            .to_str()
            .ok_or_else(|| ProcessError::StartFailed("内核路径包含无效字符".to_string()))?;
        let work_dir_str = kernel_work_dir
            .to_str()
            .ok_or_else(|| ProcessError::StartFailed("工作目录路径包含无效字符".to_string()))?;
        let config_str = config_path
            .to_str()
            .ok_or_else(|| ProcessError::StartFailed("配置文件路径包含无效字符".to_string()))?;

        // Windows: 直接启动（假设应用已以管理员权限运行）
        #[cfg(target_os = "windows")]
        {
            let _ = (tun_enabled, kernel_str, app_handle); // Windows 不使用这些参数，由应用整体权限控制
            let mut cmd = Command::new(kernel_path);
            cmd.args(["run", "-D", work_dir_str, "-c", config_str]);
            cmd.stdout(Stdio::null()).stderr(Stdio::piped());
            crate::desktop::platform::configure_std_command(&mut cmd);

            let mut child = cmd
                .spawn()
                .map_err(|e| ProcessError::StartFailed(format!("启动内核进程失败: {}", e)))?;
            self.attach_stderr_drain(&mut child)?;
            Ok(ManagedProcess::Local(child))
        }

        // Linux: TUN 模式使用 sudo + 系统密钥环提权（由前端首次收集系统密码）
        #[cfg(target_os = "linux")]
        {
            if tun_enabled {
                info!("🔐 TUN 模式启用，使用 sudo 提升内核权限");
                return crate::desktop::system::sudo_service::spawn_kernel_with_saved_password(
                    app_handle,
                    kernel_str,
                    work_dir_str,
                    config_str,
                )
                .await
                .map_err(ProcessError::StartFailed)
                .map(ManagedProcess::Local);
            } else {
                let mut cmd = Command::new(kernel_path);
                cmd.args(["run", "-D", work_dir_str, "-c", config_str]);
                cmd.stdout(Stdio::null()).stderr(Stdio::piped());

                let mut child = cmd
                    .spawn()
                    .map_err(|e| ProcessError::StartFailed(format!("启动内核进程失败: {}", e)))?;
                self.attach_stderr_drain(&mut child)?;
                Ok(ManagedProcess::Local(child))
            }
        }

        // macOS: 普通模式本地启动；TUN 模式交给 root LaunchDaemon helper，
        // GUI 保持普通用户，连接本身即会话租约（断开即停止内核）。
        #[cfg(target_os = "macos")]
        {
            let _ = kernel_str;
            if tun_enabled {
                let _ = app_handle;
                info!("🔐 macOS TUN 模式启用，通过特权辅助服务启动内核");
                if !crate::desktop::system::macos_tun_helper::helper_ready_for_current_kernel() {
                    return Err(ProcessError::PermissionError(
                        "MACOS_TUN_HELPER_NOT_READY: macOS TUN 辅助服务尚未安装或版本不匹配，请重新开启 TUN 完成一次管理员授权".to_string(),
                    ));
                }
                let session = crate::desktop::system::macos_tun_helper::HelperSession::start(
                    config_path,
                    kernel_work_dir,
                )
                .map_err(ProcessError::StartFailed)?;
                Ok(ManagedProcess::MacosTun(session))
            } else {
                let mut cmd = Command::new(kernel_path);
                cmd.args(["run", "-D", work_dir_str, "-c", config_str]);
                cmd.stdout(Stdio::null()).stderr(Stdio::piped());
                let mut child = cmd
                    .spawn()
                    .map_err(|e| ProcessError::StartFailed(format!("启动内核进程失败: {}", e)))?;
                self.attach_stderr_drain(&mut child)?;
                Ok(ManagedProcess::Local(child))
            }
        }

        // 其他平台回退
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        {
            let _ = (tun_enabled, app_handle);
            let mut cmd = Command::new(kernel_path);
            cmd.args(["run", "-D", work_dir_str, "-c", config_str]);
            cmd.stdout(Stdio::null()).stderr(Stdio::piped());

            let mut child = cmd
                .spawn()
                .map_err(|e| ProcessError::StartFailed(format!("启动内核进程失败: {}", e)))?;
            self.attach_stderr_drain(&mut child)?;
            Ok(ManagedProcess::Local(child))
        }
    }

    // 说明：Linux 仍使用 sudo 保存密码方案；macOS 已改为 LaunchDaemon helper + 会话租约。
    // 以满足“首次弹窗输入密码、后续自动提权”的产品需求。
    // 验证启动是否成功
    async fn verify_startup(&self) -> bool {
        info!("🔍 验证内核启动状态...");

        // 短轮询快速确认，不长时间阻塞启动流程
        for i in 1..=3 {
            tokio::time::sleep(Duration::from_millis(500)).await;

            if self.is_running().await {
                info!("✅ 内核状态验证通过（第{}次检查）", i);
                return true;
            } else {
                debug!("⏳ 内核尚未就绪，第{}次检查", i);
            }
        }

        error!("❌ 内核启动验证失败，多次检查都未通过");
        false
    }

    // 清理失败的进程
    async fn cleanup_failed_process(&self) -> Result<()> {
        let mut process_guard = self.process.write().await;
        if let Some(mut child) = process_guard.take() {
            let pid = child.pid();
            if let Err(e) = child.kill() {
                warn!("清理失败进程时出错: {}", e);
                // 尝试强制终止
                #[cfg(windows)]
                {
                    if let Err(e) = kill_process_by_pid(pid) {
                        error!("强制终止进程失败: {}", e);
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    let _ = kill_process_by_pid(pid);
                }
            }
        }
        self.clear_managed_pid();
        Ok(())
    }

    /// Read kernel process stderr for startup failure diagnostics.
    /// 本地进程从持续排空的 stderr 环形缓冲读取；macOS helper 会话读取其固定 stderr 文件尾部。
    pub async fn read_stderr_output(&self) -> Option<String> {
        let local = {
            let Ok(guard) = self.stderr_tail.lock() else {
                return None;
            };
            if guard.is_empty() {
                None
            } else {
                Some(guard.iter().cloned().collect::<Vec<_>>().join("\n"))
            }
        };
        if local.is_some() {
            return local;
        }
        #[cfg(target_os = "macos")]
        {
            let guard = self.process.read().await;
            if let Some(proc) = guard.as_ref() {
                return proc.stderr_tail();
            }
        }
        None
    }

    // 仅清理本程序托管过的内核 PID，避免误杀用户自行运行的 sing-box 进程。
    pub async fn kill_existing_processes(
        &self,
        app_handle: Option<&AppHandle>,
    ) -> std::io::Result<()> {
        let kernel_name = crate::desktop::platform::get_kernel_executable_name();
        let Some(pid) = self.read_managed_pid() else {
            info!("未发现托管 PID 记录，跳过内核进程清理");
            return Ok(());
        };

        #[cfg(target_os = "linux")]
        {
            match crate::desktop::platform::list_active_processes_by_name(kernel_name).await {
                Ok(active_pids) => {
                    if !active_pids.contains(&pid) {
                        info!(
                            "托管 PID {} 当前不是活跃 {} 进程（活跃 PID: {:?}），跳过清理并清除记录",
                            pid, kernel_name, active_pids
                        );
                        self.clear_managed_pid();
                        return Ok(());
                    }
                }
                Err(e) => {
                    warn!("复核 Linux 活跃内核 PID 失败，将回退到传统校验: {}", e);
                }
            }
        }

        if !self.is_pid_matching_kernel_name(pid, kernel_name).await {
            warn!(
                "托管 PID({}) 与当前内核进程名({})不匹配，已跳过清理并清除记录",
                pid, kernel_name
            );
            self.clear_managed_pid();
            return Ok(());
        }

        info!("发现托管内核进程 PID: {}，开始清理", pid);
        let kill_result = self
            .try_kill_pid_with_optional_privilege(app_handle, pid, kernel_name)
            .await;
        self.clear_managed_pid();
        sleep(Duration::from_millis(300)).await;

        match kill_result {
            Ok(()) => Ok(()),
            // TUN-07：保留错误类型，让上层能区分「权限不足」与「其他失败」
            Err(ProcessError::PermissionError(msg)) => Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                msg,
            )),
            Err(err) => Err(std::io::Error::other(err.to_string())),
        }
    }

    // 按进程名强制清理所有内核进程。
    // 用于“检测到旧内核残留导致启动冲突”场景，优先保证新启动流程可恢复。
    pub async fn force_kill_kernel_processes_by_name(
        &self,
        app_handle: Option<&AppHandle>,
    ) -> std::result::Result<(), String> {
        let kernel_name = crate::desktop::platform::get_kernel_executable_name();
        info!("按进程名强制清理内核进程: {}", kernel_name);

        #[cfg(not(target_os = "linux"))]
        let _ = app_handle;

        let plain_kill_result = crate::desktop::platform::kill_processes_by_name(kernel_name)
            .await
            .map_err(|e| format!("按进程名终止内核进程失败: {}", e));

        // 清理本地句柄与 PID 记录，避免后续状态仍指向被外部终止的旧进程。
        {
            let mut process_guard = self.process.write().await;
            *process_guard = None;
        }
        self.clear_managed_pid();

        #[cfg(target_os = "linux")]
        {
            const VERIFY_ATTEMPTS: usize = 5;
            const VERIFY_INTERVAL_MS: u64 = 400;

            if let Err(err) = plain_kill_result {
                warn!("普通权限按名称终止内核失败: {}", err);
            }

            for attempt in 1..=VERIFY_ATTEMPTS {
                sleep(Duration::from_millis(VERIFY_INTERVAL_MS)).await;

                match crate::desktop::platform::list_active_processes_by_name(kernel_name).await {
                    Ok(active_pids) if active_pids.is_empty() => {
                        info!("按进程名强制清理完成，未发现活跃 {} 进程", kernel_name);
                        return Ok(());
                    }
                    Ok(active_pids) => {
                        #[cfg(any(target_os = "linux", target_os = "macos"))]
                        if attempt == 1 {
                            if let Some(app_handle) = app_handle {
                                warn!(
                                    "普通权限按名称清理后仍检测到活跃 {} 进程 {:?}，尝试使用 sudo 继续清理",
                                    kernel_name, active_pids
                                );
                                match crate::desktop::system::sudo_service::kill_processes_by_name_with_saved_password(app_handle, kernel_name).await {
                                    Ok(_) => {
                                        continue;
                                    }
                                    Err(err) => {
                                        warn!("使用 sudo 按名称终止 {} 失败: {}", kernel_name, err);
                                    }
                                }
                            }
                        }

                        if attempt == VERIFY_ATTEMPTS {
                            return Err(format!(
                                "强制清理后仍检测到 {} 活跃进程在运行，PID: {:?}，可能存在权限不足",
                                kernel_name, active_pids
                            ));
                        }

                        info!(
                            "第{}次复核时仍检测到活跃 {} 进程: {:?}，继续等待退出",
                            attempt, kernel_name, active_pids
                        );
                    }
                    Err(e) => {
                        warn!("强制清理后状态复核失败，继续后续流程: {}", e);
                        return Ok(());
                    }
                }
            }

            Ok(())
        }

        #[cfg(target_os = "macos")]
        {
            if let Err(err) = plain_kill_result {
                warn!("普通权限按名称终止内核失败: {}", err);
            }
            // 旧版 sudo 方案可能留下 root 内核；helper 只清理本应用内核路径 / 旧版用户目录内核。
            // helper 尚未安装时给出专用错误码，前端会先完成一次管理员授权安装再重试。
            if !crate::desktop::system::macos_tun_helper::helper_ready_for_current_kernel() {
                return Err(
                    "MACOS_TUN_HELPER_NOT_READY: 清理旧版 TUN 内核前需要安装 macOS TUN 辅助服务"
                        .to_string(),
                );
            }
            crate::desktop::system::macos_tun_helper::cleanup_legacy_kernels().await;
            sleep(Duration::from_millis(300)).await;
            match crate::desktop::platform::is_process_running(kernel_name).await {
                Ok(true) => Err(format!(
                    "强制清理后仍检测到 {} 进程在运行，可能存在权限不足",
                    kernel_name
                )),
                Ok(false) => Ok(()),
                Err(e) => {
                    warn!("强制清理后状态复核失败，继续后续流程: {}", e);
                    Ok(())
                }
            }
        }

        #[cfg(all(not(target_os = "linux"), not(target_os = "macos")))]
        {
            plain_kill_result?;
            sleep(Duration::from_millis(350)).await;
            match crate::desktop::platform::is_process_running(kernel_name).await {
                Ok(true) => Err(format!(
                    "强制清理后仍检测到 {} 进程在运行，可能存在权限不足",
                    kernel_name
                )),
                Ok(false) => Ok(()),
                Err(e) => {
                    // 检测失败时不直接阻断：终止命令已成功执行，交由上层启动稳定性校验兜底。
                    warn!("强制清理后状态复核失败，继续后续流程: {}", e);
                    Ok(())
                }
            }
        }
    }

    // 停止进程
    pub async fn stop(&self, app_handle: Option<&AppHandle>) -> Result<()> {
        // 尝试关闭系统代理
        if let Err(e) = disable_system_proxy() {
            warn!("关闭系统代理失败: {}", e);
        } else {
            info!("{}", messages::INFO_SYSTEM_PROXY_DISABLED);
        }

        // 提取进程并停止它
        let mut child_opt = {
            let mut process_guard = self.process.write().await;
            process_guard.take()
        };

        if let Some(mut child) = child_opt.take() {
            match &mut child {
                ManagedProcess::Local(local) => {
                    // Windows 优先使用强制终止，避免长时间等待
                    #[cfg(windows)]
                    {
                        let pid = local.id();
                        if let Err(e) = kill_process_by_pid(pid) {
                            warn!("强制终止内核进程失败: {}", e);
                        } else {
                            info!("已强制终止内核进程 (pid={})", pid);
                        }
                    }

                    // 其他平台或兜底再尝试优雅 kill
                    match local.kill() {
                        Ok(_) => {
                            info!("{}", messages::INFO_PROCESS_STOPPED);
                            if let Err(e) = local.wait() {
                                warn!("等待内核进程终止失败: {}", e);
                            }
                        }
                        Err(e) => {
                            warn!("终止内核进程失败: {}", e);
                            #[cfg(windows)]
                            {
                                let pid = local.id();
                                if let Err(e) = kill_process_by_pid(pid) {
                                    error!("强制终止进程失败: {}", e);
                                    return Err(ProcessError::StopFailed(format!(
                                        "强制终止进程失败: {}",
                                        e
                                    )));
                                }
                            }
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                ManagedProcess::MacosTun(session) => {
                    // 通过 socket 发 stop，helper 负责 SIGTERM→SIGKILL 并回收 root 内核；
                    // 随后关闭连接即释放租约。
                    if let Err(e) = session.stop() {
                        warn!("通过 macOS TUN 辅助服务停止内核失败: {}", e);
                        return Err(ProcessError::StopFailed(format!(
                            "停止 TUN 内核失败: {}",
                            e
                        )));
                    }
                    info!("{}", messages::INFO_PROCESS_STOPPED);
                }
            }
            self.clear_managed_pid();
        } else {
            info!("没有正在运行的内核进程");
        }

        // 兜底：尝试清理托管 PID 记录对应的进程
        // TUN-07：权限不足必须上报 —— 内核以管理员身份启动时，普通权限杀不掉，
        // 用户需要知道「要以管理员身份重启应用」，而不是只看到「停止失败」。
        if let Err(e) = self.kill_existing_processes(app_handle).await {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                error!("❌ 清理托管内核进程失败（权限不足）: {}", e);
                return Err(ProcessError::PermissionError(e.to_string()));
            }
            warn!("清理托管内核进程失败: {}", e);
        }

        Ok(())
    }

    // 重启进程
    pub async fn restart(
        &self,
        app_handle: &AppHandle,
        config_path: &std::path::Path,
        tun_enabled: bool,
    ) -> Result<()> {
        info!("正在重启内核进程，TUN模式: {}", tun_enabled);
        self.stop(Some(app_handle)).await?;
        sleep(Duration::from_millis(1000)).await;
        self.start(app_handle, config_path, tun_enabled).await?;
        info!("内核进程重启完成");
        Ok(())
    }

    // 验证配置文件
    async fn validate_config(&self, config_path: &std::path::Path) -> Result<()> {
        if !config_path.exists() {
            KERNEL_STATE.update_readiness(|readiness| {
                readiness.config_validated = Some(false);
                readiness.process_spawned = Some(false);
            });
            return Err(ProcessError::ConfigError(format!(
                "配置文件不存在: {}",
                config_path.to_str().unwrap_or("unknown")
            )));
        }

        // 检查配置文件是否可读
        if let Err(e) = tokio::fs::metadata(config_path).await {
            KERNEL_STATE.update_readiness(|readiness| {
                readiness.config_validated = Some(false);
                readiness.process_spawned = Some(false);
            });
            return Err(ProcessError::ConfigError(format!(
                "无法访问配置文件: {}",
                e
            )));
        }

        // 启动前执行一次显式配置检查，避免内核启动后才暴露语法/迁移错误。
        // 走 `shared::config_validator` 公共路径，错误信息中文化与订阅写入路径保持一致。
        // 校验是阻塞命令，spawn_blocking 防止阻塞 tokio runtime 线程。
        let cp = config_path.to_path_buf();
        let outcome = tokio::task::spawn_blocking(move || {
            crate::shared::config_validator::validate_singbox_config(&cp)
        })
        .await
        .map_err(|e| ProcessError::ConfigError(format!("配置校验任务执行失败: {}", e)))?
        .map_err(ProcessError::ConfigError)?;

        match outcome {
            crate::shared::config_validator::ValidationOutcome::Valid => {
                KERNEL_STATE.update_readiness(|readiness| {
                    readiness.config_validated = Some(true);
                });
                Ok(())
            }
            crate::shared::config_validator::ValidationOutcome::Skipped { reason } => {
                warn!("启动前配置校验已跳过: {}", reason);
                KERNEL_STATE.update_readiness(|readiness| {
                    readiness.config_validated = Some(true);
                });
                Ok(())
            }
            crate::shared::config_validator::ValidationOutcome::Invalid {
                summary, raw, ..
            } => {
                KERNEL_STATE.update_readiness(|readiness| {
                    readiness.config_validated = Some(false);
                    readiness.process_spawned = Some(false);
                });
                Err(ProcessError::ConfigError(format!(
                    "配置校验失败: {}（原始错误: {}）",
                    summary, raw
                )))
            }
        }
    }

    // 检查进程是否运行（使用读锁，提升并发性能）
    pub async fn is_running(&self) -> bool {
        let has_process_handle = {
            let process_guard = self.process.read().await;
            process_guard.is_some()
        };

        if has_process_handle {
            let wrapper_exited = {
                let mut process_guard = self.process.write().await;
                if let Some(proc) = process_guard.as_mut() {
                    if proc.is_running() {
                        return true;
                    }
                    info!("托管内核进程/会话已退出");
                    *process_guard = None;
                    true
                } else {
                    false
                }
            };

            if wrapper_exited && self.has_active_managed_kernel_pid().await {
                info!("托管会话已退出，但记录的内核 PID 仍在运行");
                return true;
            }
        }

        self.has_active_managed_kernel_pid().await
    }
}

// 使用PID强制终止进程
fn kill_process_by_pid(pid: u32) -> std::io::Result<()> {
    crate::desktop::platform::kill_process_by_pid(pid).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stderr_tail_should_keep_only_recent_lines() {
        let manager = ProcessManager::new();

        for i in 0..(STDERR_TAIL_LIMIT + 25) {
            ProcessManager::push_stderr_tail(&manager.stderr_tail, format!("line-{i}"));
        }

        let output = manager
            .read_stderr_output()
            .await
            .expect("stderr tail should exist");
        let lines = output.lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), STDERR_TAIL_LIMIT);
        assert!(!output.contains("line-0"));
        assert!(output.contains(&format!("line-{}", STDERR_TAIL_LIMIT + 24)));
    }
}
