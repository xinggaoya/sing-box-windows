//! Windows Service (SCM) + Named Pipe 实现。
//!
//! 服务以 LocalSystem 运行，通过受 SDDL 保护的命名管道只允许：
//! - SYSTEM / Administrators（服务自身/安装维护）
//! - 安装时绑定的桌面用户 SID（GUI）
//!
//! 协议与 Unix 版一致：JSON lines，start 所在连接即租约。

use kernel_contract::KernelKind;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_service::define_windows_service;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::{PROTOCOL_VERSION, VERSION};

pub const SERVICE_NAME: &str = "cn.moncn.singbox.tun-helper";
pub const PIPE_NAME: &str = r"\\.\pipe\cn.moncn.singbox.tun-helper";
const STDERR_FILE: &str = "sing-box-stderr.log";
const STOP_GRACE: Duration = Duration::from_secs(3);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static OPTIONS: OnceLock<HelperOptions> = OnceLock::new();

fn helper_log_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.join("tun-helper.log")))
        .unwrap_or_else(|| PathBuf::from("tun-helper.log"))
}

/// 服务以 SYSTEM 运行且窗口隐藏，stderr 不可见；把关键错误落到安装目录日志便于排查。
fn log_line(message: &str) {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(helper_log_path())
    {
        let _ = writeln!(file, "[{}] {}", timestamp, message);
    }
}

fn normalize_kernel_kind(raw: Option<&str>) -> KernelKind {
    KernelKind::parse(raw.unwrap_or_default())
}

/// 去掉 `fs::canonicalize` 在 Windows 上添加的 `\\?\` 扩展长度前缀。
///
/// 校验路径归属时用规范化路径，但传给内核的 `-d` / `-f` 必须是普通路径：
/// Mihomo 会用 `path + "/" + 文件名` 拼地理库路径，`\\?\C:\...\mihomo/GeoSite.dat`
/// 会被 Windows 判为非法路径，导致内核启动后立即 `Parse config error` 退出。
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    const VERBATIM: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if !wide.starts_with(VERBATIM) {
        return path;
    }
    const UNC: &[u16] = &[b'U' as u16, b'N' as u16, b'C' as u16, b'\\' as u16];
    if wide.get(4..).is_some_and(|rest| rest.starts_with(UNC)) {
        let mut restored: Vec<u16> = vec![b'\\' as u16, b'\\' as u16];
        restored.extend_from_slice(&wide[8..]);
        return PathBuf::from(OsString::from_wide(&restored));
    }
    PathBuf::from(OsString::from_wide(&wide[4..]))
}

#[derive(Debug, Clone)]
pub struct HelperOptions {
    pub owner_sid: String,
    pub kernel: PathBuf,
}

impl HelperOptions {
    fn kernel_path_for(&self, kind: KernelKind) -> PathBuf {
        if kind == KernelKind::SingBox {
            return self.kernel.clone();
        }
        let executable = kind.executable_name(cfg!(target_os = "windows"));
        self.kernel
            .parent()
            .map(|dir| dir.join(executable))
            .unwrap_or_else(|| PathBuf::from(executable))
    }
}

fn parse_options(args: &[String]) -> Result<HelperOptions, String> {
    let current = std::env::current_exe().map_err(|e| format!("无法定位 helper 路径: {}", e))?;
    let default_kernel = current
        .parent()
        .map(|dir| dir.join("sing-box.exe"))
        .ok_or_else(|| "helper 路径没有父目录".to_string())?;
    let mut owner_sid: Option<String> = None;
    let mut kernel = default_kernel;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--service" | "--serve" => {}
            "--owner-sid" => {
                owner_sid = Some(
                    iter.next()
                        .ok_or_else(|| "--owner-sid 缺少参数".to_string())?
                        .clone(),
                );
            }
            "--kernel" => {
                kernel = PathBuf::from(iter.next().ok_or_else(|| "--kernel 缺少参数".to_string())?);
            }
            other => return Err(format!("未知参数: {}", other)),
        }
    }
    let owner_sid = owner_sid.ok_or_else(|| "缺少 --owner-sid".to_string())?;
    if !owner_sid.starts_with("S-1-")
        || !owner_sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err("owner SID 格式无效".to_string());
    }
    Ok(HelperOptions { owner_sid, kernel })
}

pub fn main_entry(args: Vec<String>) -> Result<(), String> {
    if !args.iter().any(|arg| arg == "--service") {
        return Err(
            "Windows 版本仅作为 Windows Service 运行（--service --owner-sid <SID>）".to_string(),
        );
    }
    let options = parse_options(&args)?;
    let _ = OPTIONS.set(options);
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .map_err(|e| format!("启动 Windows 服务调度器失败: {}", e))
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_arguments: Vec<OsString>) {
    if let Err(err) = run_service() {
        log_line(&format!("service error: {}", err));
        eprintln!("[helper] service error: {}", err);
    }
}

fn win_service_status(
    state: ServiceState,
    controls: ServiceControlAccept,
    exit_code: u32,
) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: controls,
        exit_code: ServiceExitCode::Win32(exit_code),
        checkpoint: 0,
        wait_hint: Duration::from_secs(10),
        process_id: None,
    }
}

fn run_service() -> Result<(), String> {
    let options = OPTIONS
        .get()
        .cloned()
        .ok_or_else(|| "helper 配置尚未初始化".to_string())?;
    log_line(&format!(
        "service starting: kernel={} owner_sid={}",
        options.kernel.display(),
        options.owner_sid
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_handler = Arc::clone(&stop);
    let event_handler = move |event| -> ServiceControlHandlerResult {
        match event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                stop_for_handler.store(true, Ordering::SeqCst);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };
    let status_handle = service_control_handler::register(SERVICE_NAME, event_handler)
        .map_err(|e| format!("注册服务控制处理器失败: {}", e))?;
    status_handle
        .set_service_status(win_service_status(
            ServiceState::StartPending,
            ServiceControlAccept::empty(),
            0,
        ))
        .map_err(|e| format!("设置服务状态失败: {}", e))?;

    let shared = SharedState::new(options)?;
    let shared_for_worker = Arc::clone(&shared);
    let stop_for_worker = Arc::clone(&stop);
    let _ = std::thread::Builder::new()
        .name("singbox-tun-helper-pipe".to_string())
        .spawn(move || accept_loop(shared_for_worker, stop_for_worker));

    status_handle
        .set_service_status(win_service_status(
            ServiceState::Running,
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            0,
        ))
        .map_err(|e| format!("设置服务运行状态失败: {}", e))?;
    log_line("service running");

    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(80));
    }
    log_line("service stopping");
    shared.stop_all();
    let _ = fs::remove_file(
        shared
            .options
            .kernel
            .parent()
            .map(|p| p.join("tun-helper.kernel.pid"))
            .unwrap_or_default(),
    );
    let _ = status_handle.set_service_status(win_service_status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        0,
    ));
    Ok(())
}

fn wide(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct PipeHandle(HANDLE);

// SAFETY: Win32 HANDLE 可跨线程使用；每个 PipeHandle 独占所有权，关闭只发生一次。
unsafe impl Send for PipeHandle {}

impl Read for PipeHandle {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                self.0,
                buf.as_mut_ptr(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            // ERROR_BROKEN_PIPE = 109：客户端关闭了句柄（会话租约结束）
            if err.raw_os_error() == Some(109) {
                return Ok(0);
            }
            return Err(err);
        }
        Ok(read as usize)
    }
}

impl Write for PipeHandle {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                self.0,
                buf.as_ptr(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(written as usize)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = unsafe { FlushFileBuffers(self.0) };
        Ok(())
    }
}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = DisconnectNamedPipe(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn create_pipe_instance(shared: &SharedState) -> Result<PipeHandle, String> {
    let sddl = format!(
        "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{})",
        shared.options.owner_sid
    );
    let sddl_wide = wide(&sddl);
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!(
            "构建管道安全描述符失败: {}",
            std::io::Error::last_os_error()
        ));
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let name_wide = wide(PIPE_NAME);
    let handle = unsafe {
        CreateNamedPipeW(
            name_wide.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            &sa,
        )
    };
    unsafe {
        LocalFree(sd);
    }
    if handle == INVALID_HANDLE_VALUE {
        return Err(format!(
            "创建命名管道失败: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(PipeHandle(handle))
}

fn accept_loop(shared: Arc<SharedState>, stop: Arc<AtomicBool>) {
    let mut pipe_failures: u64 = 0;
    while !stop.load(Ordering::SeqCst) {
        let pipe = match create_pipe_instance(&shared) {
            Ok(pipe) => {
                if pipe_failures > 0 {
                    log_line(&format!(
                        "named pipe created after {} failures",
                        pipe_failures
                    ));
                    pipe_failures = 0;
                }
                pipe
            }
            Err(err) => {
                pipe_failures += 1;
                if pipe_failures == 1 || pipe_failures.is_multiple_of(40) {
                    log_line(&format!(
                        "create named pipe failed ({}): {}",
                        pipe_failures, err
                    ));
                }
                eprintln!("[helper] {}", err);
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
        };
        let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) };
        if connected == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_PIPE_CONNECTED {
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }
        }
        let shared = Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("singbox-tun-helper-client".to_string())
            .spawn(move || handle_connection(shared, pipe));
    }
}

#[derive(Debug, Clone, Serialize)]
struct Response {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    running: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cleaned: Option<usize>,
}

impl Response {
    fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            protocol: None,
            version: None,
            kernel_sha256: None,
            pid: None,
            running: None,
            cleaned: None,
        }
    }
    fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            protocol: None,
            version: None,
            kernel_sha256: None,
            pid: None,
            running: None,
            cleaned: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Request {
    action: String,
    #[serde(default)]
    config_path: Option<String>,
    #[serde(default)]
    work_dir: Option<String>,
    #[serde(default)]
    kernel: Option<String>,
}

struct ActiveSession {
    token: u64,
    child: Child,
    pid: u32,
    config_copy: PathBuf,
}

struct SharedState {
    options: HelperOptions,
    active: Mutex<Option<ActiveSession>>,
    next_token: AtomicU64,
    pid_file: PathBuf,
}

impl SharedState {
    fn new(options: HelperOptions) -> Result<Arc<Self>, String> {
        let existing: Vec<PathBuf> = KernelKind::ALL
            .iter()
            .map(|kind| options.kernel_path_for(*kind))
            .filter(|path| path.is_file())
            .collect();
        if existing.is_empty() {
            let expected: Vec<String> = KernelKind::ALL
                .iter()
                .map(|kind| options.kernel_path_for(*kind).display().to_string())
                .collect();
            return Err(format!("内核副本不存在: {}", expected.join(" / ")));
        }
        let mut readable = false;
        for path in &existing {
            if sha256_file(path).is_ok() {
                readable = true;
                break;
            }
        }
        if !readable {
            return Err("无法读取任何内核副本".to_string());
        }
        let pid_file = options
            .kernel
            .parent()
            .map(|p| p.join("tun-helper.kernel.pid"))
            .unwrap_or_else(|| PathBuf::from("tun-helper.kernel.pid"));
        Ok(Arc::new(Self {
            options,
            active: Mutex::new(None),
            next_token: AtomicU64::new(1),
            pid_file,
        }))
    }

    fn kernel_sha256_for(&self, kind: KernelKind) -> Result<String, String> {
        let path = self.options.kernel_path_for(kind);
        if !path.is_file() {
            return Err(format!(
                "{} 内核副本不存在: {}",
                kind.as_str(),
                path.display()
            ));
        }
        sha256_file(&path)
    }

    fn cleanup_session_files(&self, session: &ActiveSession) {
        let _ = fs::remove_file(&self.pid_file);
        let _ = fs::remove_file(&session.config_copy);
    }

    fn refresh_locked(&self, guard: &mut Option<ActiveSession>) -> bool {
        let exited = match guard.as_mut() {
            Some(session) => matches!(session.child.try_wait(), Ok(Some(_))),
            None => false,
        };
        if exited {
            if let Some(session) = guard.take() {
                self.cleanup_session_files(&session);
            }
            return false;
        }
        guard.is_some()
    }

    fn stop_session(&self, token: Option<u64>) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let should_take = match guard.as_ref() {
            Some(session) => token.is_none() || token == Some(session.token),
            None => false,
        };
        if !should_take {
            return;
        }
        if let Some(mut session) = guard.take() {
            let deadline = Instant::now() + STOP_GRACE;
            // 先尝试正常结束（若内核已自行退出则直接回收），再强制终止。
            while Instant::now() < deadline {
                match session.child.try_wait() {
                    Ok(Some(_)) => {
                        self.cleanup_session_files(&session);
                        return;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(_) => break,
                }
            }
            let _ = session.child.kill();
            let _ = session.child.wait();
            self.cleanup_session_files(&session);
        }
    }

    fn stop_all(&self) {
        self.stop_session(None);
    }

    fn kill_stale_kernels(&self) -> usize {
        let mut killed = 0usize;
        for kind in KernelKind::ALL {
            let name = kind.executable_name(true);
            let output = Command::new("taskkill")
                .args(["/F", "/IM", name])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            if matches!(output, Ok(output) if output.status.success()) {
                killed += 1;
            }
        }
        killed
    }

    fn validate_paths(&self, request: &Request) -> Result<(PathBuf, PathBuf), String> {
        let config = request
            .config_path
            .as_deref()
            .ok_or_else(|| "缺少 config_path".to_string())?;
        let work_dir = request
            .work_dir
            .as_deref()
            .ok_or_else(|| "缺少 work_dir".to_string())?;
        let config =
            fs::canonicalize(config).map_err(|e| format!("配置文件不可访问 {}: {}", config, e))?;
        let work_dir = fs::canonicalize(work_dir)
            .map_err(|e| format!("工作目录不可访问 {}: {}", work_dir, e))?;
        if !config.is_file() {
            return Err("config_path 不是普通文件".to_string());
        }
        if !work_dir.is_dir() {
            return Err("work_dir 不是目录".to_string());
        }
        if !config.starts_with(&work_dir) {
            return Err("config_path 必须位于 work_dir 内".to_string());
        }
        Ok((
            strip_verbatim_prefix(config),
            strip_verbatim_prefix(work_dir),
        ))
    }

    fn sanitized_config(
        &self,
        config: &Path,
        work_dir: &Path,
        token: u64,
        kind: KernelKind,
    ) -> Result<PathBuf, String> {
        let parent = self
            .options
            .kernel
            .parent()
            .ok_or_else(|| "内核路径没有父目录".to_string())?;
        // YAML 内核（Mihomo）不做 JSON 清洗，直接以临时副本传入；
        // JSON 内核（sing-box）才把日志/缓存输出改写到用户工作目录。
        if !kind.config_file_name().ends_with(".json") {
            let original = fs::read(config)
                .map_err(|e| format!("无法读取配置文件 {}: {}", config.display(), e))?;
            let copy_path = parent.join(format!("tun-config-{}.yaml", token));
            let _ = fs::remove_file(&copy_path);
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&copy_path)
                .map_err(|e| format!("无法创建临时配置 {}: {}", copy_path.display(), e))?;
            file.write_all(&original)
                .and_then(|_| file.sync_all())
                .map_err(|e| format!("写入临时配置失败: {}", e))?;
            return Ok(copy_path);
        }
        let original = fs::read_to_string(config)
            .map_err(|e| format!("无法读取配置文件 {}: {}", config.display(), e))?;
        let mut value: serde_json::Value =
            serde_json::from_str(&original).map_err(|e| format!("配置不是有效 JSON: {}", e))?;
        let Some(root) = value.as_object_mut() else {
            return Err("配置文件顶层必须是 JSON 对象".to_string());
        };
        let log = root
            .entry("log".to_string())
            .or_insert_with(|| serde_json::json!({}));
        if !log.is_object() {
            *log = serde_json::json!({});
        }
        if let Some(log_obj) = log.as_object_mut() {
            log_obj.insert(
                "output".to_string(),
                serde_json::json!(work_dir.join("sing-box.log").to_string_lossy()),
            );
        }
        if let Some(cache) = root
            .get_mut("experimental")
            .and_then(|v| v.as_object_mut())
            .and_then(|exp| exp.get_mut("cache_file"))
            .and_then(|v| v.as_object_mut())
        {
            cache.insert(
                "path".to_string(),
                serde_json::json!(work_dir.join("cache.db").to_string_lossy()),
            );
        }
        let copy_path = parent.join(format!("tun-config-{}.json", token));
        let _ = fs::remove_file(&copy_path);
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&copy_path)
            .map_err(|e| format!("无法创建临时配置 {}: {}", copy_path.display(), e))?;
        let bytes = serde_json::to_vec(&value).map_err(|e| format!("序列化配置失败: {}", e))?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| format!("写入临时配置失败: {}", e))?;
        Ok(copy_path)
    }

    fn start_session(&self, request: &Request) -> Result<(u64, u32), String> {
        let (config, work_dir) = self.validate_paths(request)?;
        let kind = normalize_kernel_kind(request.kernel.as_deref());
        let kernel_path = self.options.kernel_path_for(kind);
        if !kernel_path.is_file() {
            return Err(format!(
                "{} 内核副本不存在: {}",
                kind.as_str(),
                kernel_path.display()
            ));
        }
        if self.status().0 {
            return Err("已有 TUN 内核会话在运行".to_string());
        }
        let stale = self.kill_stale_kernels();
        if stale > 0 {
            eprintln!("[helper] cleaned stale kernel process(es)");
        }
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if self.refresh_locked(&mut guard) {
            return Err("已有 TUN 内核会话在运行".to_string());
        }
        let token = self.next_token.fetch_add(1, Ordering::SeqCst);
        let config_copy = self.sanitized_config(&config, &work_dir, token, kind)?;
        let stderr_path = work_dir.join(STDERR_FILE);
        let stderr = match OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&stderr_path)
        {
            Ok(file) => file,
            Err(e) => {
                let _ = fs::remove_file(&config_copy);
                return Err(format!(
                    "无法创建内核 stderr 日志 {}: {}",
                    stderr_path.display(),
                    e
                ));
            }
        };
        // Mihomo 把日志写到 stdout，只重定向 stderr 会把启动失败原因全部吞掉。
        let stdout = match stderr.try_clone() {
            Ok(file) => file,
            Err(e) => {
                let _ = fs::remove_file(&config_copy);
                return Err(format!(
                    "无法复制内核日志句柄 {}: {}",
                    stderr_path.display(),
                    e
                ));
            }
        };
        let work_dir_str = work_dir.to_string_lossy();
        let config_copy_str = config_copy.to_string_lossy();
        let mut command = Command::new(&kernel_path);
        command.args(kind.launch_args(&work_dir_str, &config_copy_str));
        command
            .current_dir(&work_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        let child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                let _ = fs::remove_file(&config_copy);
                return Err(format!("启动 TUN 内核失败: {}", e));
            }
        };
        let pid = child.id();
        let _ = fs::write(&self.pid_file, pid.to_string());
        *guard = Some(ActiveSession {
            token,
            child,
            pid,
            config_copy,
        });
        Ok((token, pid))
    }

    fn status(&self) -> (bool, Option<u32>) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let running = self.refresh_locked(&mut guard);
        (running, guard.as_ref().map(|s| s.pid))
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|e| format!("无法读取内核文件 {}: {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("读取内核文件失败: {}", e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn write_response<W: Write>(writer: &mut W, response: &Response) -> std::io::Result<()> {
    serde_json::to_writer(&mut *writer, response)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    writer.write_all(b"\n")?;
    writer.flush()
}

fn read_line(reader: &mut BufReader<PipeHandle>) -> Result<Option<String>, String> {
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| format!("读取 helper 请求失败: {}", e))?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(line))
}

fn handle_connection(shared: Arc<SharedState>, pipe: PipeHandle) {
    let mut reader = BufReader::new(pipe);
    loop {
        let line = match read_line(&mut reader) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Request = match serde_json::from_str(trimmed) {
            Ok(request) => request,
            Err(err) => {
                let _ = write_response(
                    reader.get_mut(),
                    &Response::error(format!("invalid_request: {}", err)),
                );
                continue;
            }
        };
        match request.action.as_str() {
            "ping" => {
                let kind = normalize_kernel_kind(request.kernel.as_deref());
                match shared.kernel_sha256_for(kind) {
                    Ok(hash) => {
                        let mut response = Response::ok();
                        response.protocol = Some(PROTOCOL_VERSION);
                        response.version = Some(VERSION.to_string());
                        response.kernel_sha256 = Some(hash);
                        let _ = write_response(reader.get_mut(), &response);
                    }
                    Err(err) => {
                        let _ = write_response(reader.get_mut(), &Response::error(err));
                    }
                }
            }
            "status" => {
                let (running, pid) = shared.status();
                let mut response = Response::ok();
                response.running = Some(running);
                response.pid = pid;
                let _ = write_response(reader.get_mut(), &response);
            }
            "cleanup" => {
                let (running, _) = shared.status();
                if running {
                    let _ = write_response(reader.get_mut(), &Response::error("busy"));
                    continue;
                }
                let cleaned = shared.kill_stale_kernels();
                let mut response = Response::ok();
                response.cleaned = Some(cleaned);
                let _ = write_response(reader.get_mut(), &response);
            }
            "start" => match shared.start_session(&request) {
                Ok((token, pid)) => {
                    let mut response = Response::ok();
                    response.pid = Some(pid);
                    if write_response(reader.get_mut(), &response).is_err() {
                        shared.stop_session(Some(token));
                        return;
                    }
                    // 连接即租约：直到 stop / 客户端断开 / 服务停止。
                    loop {
                        let line = match read_line(&mut reader) {
                            Ok(Some(line)) => line,
                            Ok(None) => {
                                shared.stop_session(Some(token));
                                return;
                            }
                            Err(_) => {
                                shared.stop_session(Some(token));
                                return;
                            }
                        };
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let session_req: Request = match serde_json::from_str(trimmed) {
                            Ok(req) => req,
                            Err(err) => {
                                let _ = write_response(
                                    reader.get_mut(),
                                    &Response::error(format!("invalid_request: {}", err)),
                                );
                                continue;
                            }
                        };
                        match session_req.action.as_str() {
                            "stop" => {
                                shared.stop_session(Some(token));
                                let _ = write_response(reader.get_mut(), &Response::ok());
                                return;
                            }
                            "status" => {
                                let (running, pid) = shared.status();
                                let mut response = Response::ok();
                                response.running = Some(running);
                                response.pid = pid;
                                let _ = write_response(reader.get_mut(), &response);
                            }
                            _ => {
                                let _ = write_response(
                                    reader.get_mut(),
                                    &Response::error("unsupported_action"),
                                );
                            }
                        }
                    }
                }
                Err(err) => {
                    let _ = write_response(reader.get_mut(), &Response::error(err));
                }
            },
            other => {
                let _ = write_response(
                    reader.get_mut(),
                    &Response::error(format!("unknown_action: {}", other)),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_verbatim_prefix_from_canonical_paths() {
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\C:\Users\demo\mihomo")),
            PathBuf::from(r"C:\Users\demo\mihomo")
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\UNC\server\share\dir")),
            PathBuf::from(r"\\server\share\dir")
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"C:\Users\demo\mihomo")),
            PathBuf::from(r"C:\Users\demo\mihomo")
        );
    }
}
