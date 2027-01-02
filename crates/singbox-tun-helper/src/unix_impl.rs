//! macOS TUN 特权 helper。
//!
//! 设计参考 Clash Verge Rev 的 launchd service 与 Proxy Bridge 的会话租约：
//! - 只以 root 身份由 LaunchDaemon 启动，GUI 永远普通权限；
//! - 监听仅属主可访问的 Unix socket，只接受启动 / 停止 / 查询 / 清理请求；
//! - 真正执行的永远是 helper 同目录下 root 拥有的 sing-box 副本；
//! - 启动请求所在连接即租约：连接断开（GUI 正常退出或崩溃）立即停止并回收内核进程；
//! - 启动前清洗配置中的日志 / 缓存输出路径，只允许写回用户工作目录，避免 root 文件残留。
//!
//! 该 crate 在非 macOS 的 Unix 上也能编译与测试（仅用于本地单元/集成测试）；
//! Windows 构建为无操作桩，不参与桌面功能。

#[cfg(unix)]
pub mod unix_impl {
    use kernel_contract::KernelKind;
    use serde::{Deserialize, Serialize};
    use sha2::{Digest, Sha256};
    use std::fs::{self, File, OpenOptions};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    pub const PROTOCOL_VERSION: u32 = 2;
    #[cfg(target_os = "macos")]
    pub const DEFAULT_SOCKET: &str = "/var/run/cn.moncn.singbox.tun-helper.sock";
    #[cfg(not(target_os = "macos"))]
    pub const DEFAULT_SOCKET: &str = "/run/cn.moncn.singbox.tun-helper.sock";
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");
    const STDERR_FILE: &str = "sing-box-stderr.log";
    const STOP_GRACE: Duration = Duration::from_secs(3);

    static SHUTDOWN: AtomicBool = AtomicBool::new(false);

    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    fn peer_credentials(stream: &UnixStream) -> Option<(u32, u32)> {
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
        (rc == 0).then_some((uid as u32, gid as u32))
    }

    #[cfg(target_os = "linux")]
    fn peer_credentials(stream: &UnixStream) -> Option<(u32, u32)> {
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                &mut cred as *mut libc::ucred as *mut libc::c_void,
                &mut len,
            )
        };
        (rc == 0).then_some((cred.uid, cred.gid))
    }

    #[cfg(not(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )))]
    fn peer_credentials(_stream: &UnixStream) -> Option<(u32, u32)> {
        None
    }

    fn euid() -> u32 {
        unsafe { libc::geteuid() as u32 }
    }

    fn set_socket_owner(path: &Path, uid: u32, gid: u32) {
        if euid() != 0 {
            return;
        }
        if let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) {
            let rc = unsafe { libc::chown(c_path.as_ptr(), uid, gid) };
            if rc != 0 {
                eprintln!(
                    "[helper] chown socket failed: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }

    fn chown_file(path: &Path, uid: u32, gid: u32) {
        if euid() != 0 {
            return;
        }
        if let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) {
            let _ = unsafe { libc::chown(c_path.as_ptr(), uid, gid) };
        }
    }

    fn chown_known_workdir_files(work_dir: &Path, uid: u32, gid: u32) {
        for name in [
            "sing-box.log",
            "sing-box.log.1",
            "sing-box.log.2",
            "sing-box.log.3",
            "cache.db",
            "GeoSite.dat",
            "GeoIP.dat",
            "Country.mmdb",
            "ASN.mmdb",
            ".managed-kernel.pid",
            STDERR_FILE,
        ] {
            chown_file(&work_dir.join(name), uid, gid);
        }
    }

    fn sha256_file(path: &Path) -> Result<String, String> {
        let mut file =
            File::open(path).map_err(|e| format!("无法读取内核文件 {}: {}", path.display(), e))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("读取内核文件失败: {}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(format!("{:x}", hasher.finalize()))
    }

    fn normalize_kernel_kind(raw: Option<&str>) -> KernelKind {
        KernelKind::parse(raw.unwrap_or_default())
    }

    fn is_owned_kernel_path(executable: &str, kernels: &[String]) -> bool {
        if kernels.iter().any(|kernel| kernel == executable) {
            return true;
        }
        let is_kernel_name = KernelKind::ALL.iter().any(|kind| {
            let name = kind.executable_name(false);
            executable == name || executable.ends_with(&format!("/{}", name))
        });
        is_kernel_name
            && (executable.contains("cn.moncn.singbox")
                || executable.contains("/sing-box-windows/"))
    }

    #[derive(Debug, Clone)]
    pub struct HelperOptions {
        pub socket: PathBuf,
        pub owner_uid: u32,
        pub owner_gid: u32,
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

        pub fn parse(args: &[String]) -> Result<Self, String> {
            let current =
                std::env::current_exe().map_err(|e| format!("无法定位 helper 路径: {}", e))?;
            let default_kernel = current
                .parent()
                .map(|dir| dir.join("sing-box"))
                .ok_or_else(|| "helper 路径没有父目录".to_string())?;
            let mut options = Self {
                socket: PathBuf::from(DEFAULT_SOCKET),
                owner_uid: euid(),
                owner_gid: unsafe { libc::getegid() as u32 },
                kernel: default_kernel,
            };
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--serve" => {}
                    "--socket" => {
                        options.socket = PathBuf::from(
                            iter.next().ok_or_else(|| "--socket 缺少参数".to_string())?,
                        );
                    }
                    "--kernel" => {
                        options.kernel = PathBuf::from(
                            iter.next().ok_or_else(|| "--kernel 缺少参数".to_string())?,
                        );
                    }
                    "--owner-uid" => {
                        options.owner_uid = iter
                            .next()
                            .ok_or_else(|| "--owner-uid 缺少参数".to_string())?
                            .parse()
                            .map_err(|_| "--owner-uid 不是有效数字".to_string())?;
                    }
                    "--owner-gid" => {
                        options.owner_gid = iter
                            .next()
                            .ok_or_else(|| "--owner-gid 缺少参数".to_string())?
                            .parse()
                            .map_err(|_| "--owner-gid 不是有效数字".to_string())?;
                    }
                    other => return Err(format!("未知参数: {}", other)),
                }
            }
            if options.owner_uid == 0 {
                return Err("owner uid 不能是 root（GUI 不应以 root 运行）".to_string());
            }
            Ok(options)
        }

        pub fn pid_file(&self) -> PathBuf {
            self.socket
                .with_file_name("cn.moncn.singbox.tun-helper.kernel.pid")
        }
    }

    #[derive(Debug, Serialize)]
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
        work_dir: PathBuf,
        stderr_path: PathBuf,
        config_copy: PathBuf,
    }

    pub struct SharedState {
        options: HelperOptions,
        kernel_sha256: String,
        active: Mutex<Option<ActiveSession>>,
        next_token: AtomicU64,
    }

    impl SharedState {
        pub fn new(options: HelperOptions) -> Result<Arc<Self>, String> {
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
            let mut kernel_sha256 = None;
            for path in &existing {
                if let Ok(hash) = sha256_file(path) {
                    kernel_sha256 = Some(hash);
                    break;
                }
            }
            let kernel_sha256 = kernel_sha256.ok_or_else(|| "无法读取任何内核副本".to_string())?;
            Ok(Arc::new(Self {
                options,
                kernel_sha256,
                active: Mutex::new(None),
                next_token: AtomicU64::new(1),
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
            let _ = fs::remove_file(self.options.pid_file());
            let _ = fs::remove_file(&session.config_copy);
            chown_file(
                &session.stderr_path,
                self.options.owner_uid,
                self.options.owner_gid,
            );
            chown_known_workdir_files(
                &session.work_dir,
                self.options.owner_uid,
                self.options.owner_gid,
            );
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

        fn stop_session(&self, token: Option<u64>) -> Result<(), String> {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let should_take = match guard.as_ref() {
                Some(session) => token.is_none() || token == Some(session.token),
                None => false,
            };
            if !should_take {
                return Ok(());
            }
            if let Some(mut session) = guard.take() {
                let pid = session.pid;
                let _ = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
                let deadline = Instant::now() + STOP_GRACE;
                let mut exited = false;
                while Instant::now() < deadline {
                    match session.child.try_wait() {
                        Ok(Some(_)) => {
                            exited = true;
                            break;
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                        Err(_) => break,
                    }
                }
                if !exited {
                    let _ = session.child.kill();
                }
                let _ = session.child.wait();
                self.cleanup_session_files(&session);
            }
            Ok(())
        }

        fn stop_all(&self) {
            let _ = self.stop_session(None);
        }

        #[cfg(target_os = "macos")]
        fn kill_stale_kernels(&self) -> usize {
            let active_pid = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|s| s.pid);
            let output = match Command::new("ps")
                .args(["-axo", "uid=,pid=,comm="])
                .output()
            {
                Ok(output) if output.status.success() => output,
                _ => return 0,
            };
            let kernels: Vec<String> = KernelKind::ALL
                .iter()
                .map(|kind| {
                    self.options
                        .kernel_path_for(*kind)
                        .to_string_lossy()
                        .to_string()
                })
                .collect();
            let mut killed = 0usize;
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let mut parts = line.split_whitespace();
                // ps 输出：uid= pid= comm=（comm 可能是含空格的完整路径，剩余部分合并）
                let _uid = parts.next();
                let pid = match parts.next().and_then(|v| v.parse::<u32>().ok()) {
                    Some(pid) => pid,
                    None => continue,
                };
                let comm = parts.collect::<Vec<_>>().join(" ");
                if Some(pid) == active_pid || pid == std::process::id() {
                    continue;
                }
                if !is_owned_kernel_path(&comm, &kernels) {
                    continue;
                }
                let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
                if rc == 0 {
                    killed += 1;
                }
            }
            killed
        }

        #[cfg(not(target_os = "macos"))]
        fn kill_stale_kernels(&self) -> usize {
            let active_pid = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|s| s.pid);
            let kernels: Vec<String> = KernelKind::ALL
                .iter()
                .map(|kind| {
                    self.options
                        .kernel_path_for(*kind)
                        .to_string_lossy()
                        .to_string()
                })
                .collect();
            let mut killed = 0usize;
            let Ok(entries) = fs::read_dir("/proc") else {
                return 0;
            };
            for entry in entries.flatten() {
                let pid = match entry.file_name().to_string_lossy().parse::<u32>() {
                    Ok(pid) => pid,
                    Err(_) => continue,
                };
                if Some(pid) == active_pid || pid == std::process::id() {
                    continue;
                }
                let Ok(exe) = fs::read_link(format!("/proc/{}/exe", pid)) else {
                    continue;
                };
                let exe = exe.to_string_lossy();
                if !is_owned_kernel_path(&exe, &kernels) {
                    continue;
                }
                let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
                if rc == 0 {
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
            let config = fs::canonicalize(config)
                .map_err(|e| format!("配置文件不可访问 {}: {}", config, e))?;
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
            Ok((config, work_dir))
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
                .socket
                .parent()
                .ok_or_else(|| "socket 路径没有父目录".to_string())?;
            // YAML 内核（Mihomo）不做 JSON 清洗，直接以 0600 临时副本传入；
            // JSON 内核（sing-box）才把日志/缓存输出改写到用户工作目录。
            if !kind.config_file_name().ends_with(".json") {
                let original = fs::read(config)
                    .map_err(|e| format!("无法读取配置文件 {}: {}", config.display(), e))?;
                let copy_path = parent.join(format!("cn.moncn.singbox.tun-config-{}.yaml", token));
                let _ = fs::remove_file(&copy_path);
                let mut options = OpenOptions::new();
                options.create_new(true).write(true).mode(0o600);
                let mut file = options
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
            // 根进程只允许把日志 / 缓存写回用户工作目录内，避免 config 里的绝对路径被用来写 root 文件。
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
            let copy_path = parent.join(format!("cn.moncn.singbox.tun-config-{}.json", token));
            let _ = fs::remove_file(&copy_path);
            let mut options = OpenOptions::new();
            options.create_new(true).write(true).mode(0o600);
            let mut file = options
                .open(&copy_path)
                .map_err(|e| format!("无法创建临时配置 {}: {}", copy_path.display(), e))?;
            let bytes = serde_json::to_vec(&value).map_err(|e| format!("序列化配置失败: {}", e))?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|e| format!("写入临时配置失败: {}", e))?;
            Ok(copy_path)
        }

        fn start_session(
            &self,
            stream: &UnixStream,
            request: &Request,
        ) -> Result<(u64, u32), String> {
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
            if euid() == 0 {
                let meta =
                    fs::metadata(&kernel_path).map_err(|e| format!("无法检查内核副本: {}", e))?;
                if meta.uid() != 0 || meta.mode() & 0o022 != 0 {
                    return Err("内核副本必须归 root 所有且不可被组/其他用户写入".to_string());
                }
            }
            let stale = self.kill_stale_kernels();
            if stale > 0 {
                eprintln!("[helper] killed {} stale kernel process(es)", stale);
            }
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if self.refresh_locked(&mut guard) {
                return Err("已有 TUN 内核会话在运行".to_string());
            }
            chown_known_workdir_files(&work_dir, self.options.owner_uid, self.options.owner_gid);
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
            chown_file(&stderr_path, self.options.owner_uid, self.options.owner_gid);
            let (peer_uid, peer_gid) = peer_credentials(stream)
                .unwrap_or((self.options.owner_uid, self.options.owner_gid));
            let work_dir_str = work_dir.to_string_lossy();
            let config_copy_str = config_copy.to_string_lossy();
            let mut command = Command::new(&kernel_path);
            command.args(kind.launch_args(&work_dir_str, &config_copy_str));
            command
                .current_dir(&work_dir)
                .env("SUDO_UID", peer_uid.to_string())
                .env("SUDO_GID", peer_gid.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::from(stderr));
            let child = match command.spawn() {
                Ok(child) => child,
                Err(e) => {
                    let _ = fs::remove_file(&config_copy);
                    return Err(format!("启动 TUN 内核失败: {}", e));
                }
            };
            let pid = child.id();
            if let Some(parent) = self.options.pid_file().parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(self.options.pid_file(), pid.to_string());
            chown_file(
                &self.options.pid_file(),
                self.options.owner_uid,
                self.options.owner_gid,
            );
            *guard = Some(ActiveSession {
                token,
                child,
                pid,
                work_dir,
                stderr_path,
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

    fn write_response<W: Write>(writer: &mut W, response: &Response) -> std::io::Result<()> {
        serde_json::to_writer(&mut *writer, response)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        writer.write_all(b"\n")?;
        writer.flush()
    }

    fn handle_connection(shared: Arc<SharedState>, stream: UnixStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        if let Some((uid, _gid)) = peer_credentials(&stream) {
            if uid != shared.options.owner_uid {
                let mut writer = &stream;
                let _ = write_response(&mut writer, &Response::error("permission_denied"));
                return;
            }
        }
        let writer_stream = match stream.try_clone() {
            Ok(stream) => stream,
            Err(_) => return,
        };
        let mut writer = writer_stream;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        || err.kind() == std::io::ErrorKind::TimedOut
                        || err.kind() == std::io::ErrorKind::Interrupted =>
                {
                    if SHUTDOWN.load(Ordering::SeqCst) {
                        break;
                    }
                    continue;
                }
                Err(_) => break,
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let request: Request = match serde_json::from_str(trimmed) {
                Ok(request) => request,
                Err(err) => {
                    let _ = write_response(
                        &mut writer,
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
                            let _ = write_response(&mut writer, &response);
                        }
                        Err(err) => {
                            let _ = write_response(&mut writer, &Response::error(err));
                        }
                    }
                }
                "status" => {
                    let (running, pid) = shared.status();
                    let mut response = Response::ok();
                    response.running = Some(running);
                    response.pid = pid;
                    let _ = write_response(&mut writer, &response);
                }
                "cleanup" => {
                    let (running, _) = shared.status();
                    if running {
                        let _ = write_response(&mut writer, &Response::error("busy"));
                        continue;
                    }
                    let cleaned = shared.kill_stale_kernels();
                    let mut response = Response::ok();
                    response.cleaned = Some(cleaned);
                    let _ = write_response(&mut writer, &response);
                }
                "start" => {
                    let stream_ref = reader.get_ref();
                    match shared.start_session(stream_ref, &request) {
                        Ok((token, pid)) => {
                            let mut response = Response::ok();
                            response.pid = Some(pid);
                            if write_response(&mut writer, &response).is_err() {
                                let _ = shared.stop_session(Some(token));
                                return;
                            }
                            // 该连接现在承载会话租约：直到 stop / EOF / helper 关闭。
                            loop {
                                line.clear();
                                match reader.read_line(&mut line) {
                                    Ok(0) => {
                                        let _ = shared.stop_session(Some(token));
                                        return;
                                    }
                                    Ok(_) => {
                                        let trimmed = line.trim();
                                        if trimmed.is_empty() {
                                            continue;
                                        }
                                        let session_req: Request =
                                            match serde_json::from_str(trimmed) {
                                                Ok(req) => req,
                                                Err(err) => {
                                                    let _ = write_response(
                                                        &mut writer,
                                                        &Response::error(format!(
                                                            "invalid_request: {}",
                                                            err
                                                        )),
                                                    );
                                                    continue;
                                                }
                                            };
                                        match session_req.action.as_str() {
                                            "stop" => {
                                                let _ = shared.stop_session(Some(token));
                                                let _ =
                                                    write_response(&mut writer, &Response::ok());
                                                return;
                                            }
                                            "status" => {
                                                let mut guard = shared
                                                    .active
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                let running = shared.refresh_locked(&mut guard);
                                                let pid = guard.as_ref().map(|s| s.pid);
                                                drop(guard);
                                                let mut response = Response::ok();
                                                response.running = Some(running);
                                                response.pid = pid;
                                                let _ = write_response(&mut writer, &response);
                                            }
                                            _ => {
                                                let _ = write_response(
                                                    &mut writer,
                                                    &Response::error("unsupported_action"),
                                                );
                                            }
                                        }
                                    }
                                    Err(err)
                                        if err.kind() == std::io::ErrorKind::WouldBlock
                                            || err.kind() == std::io::ErrorKind::TimedOut
                                            || err.kind() == std::io::ErrorKind::Interrupted =>
                                    {
                                        if SHUTDOWN.load(Ordering::SeqCst) {
                                            let _ = shared.stop_session(Some(token));
                                            return;
                                        }
                                        continue;
                                    }
                                    Err(_) => {
                                        let _ = shared.stop_session(Some(token));
                                        return;
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            let _ = write_response(&mut writer, &Response::error(err));
                        }
                    }
                }
                other => {
                    let _ = write_response(
                        &mut writer,
                        &Response::error(format!("unknown_action: {}", other)),
                    );
                }
            }
        }
        if SHUTDOWN.load(Ordering::SeqCst) {
            shared.stop_all();
        }
    }

    extern "C" fn handle_signal(_signal: libc::c_int) {
        SHUTDOWN.store(true, Ordering::SeqCst);
    }

    pub fn run() -> Result<(), String> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|arg| arg == "--version") {
            println!("{}", VERSION);
            return Ok(());
        }
        let options = HelperOptions::parse(&args)?;
        // socket 创建前收紧 umask，避免 bind 与 chmod 之间的短暂窗口
        unsafe {
            libc::umask(0o077);
        }
        let shared = SharedState::new(options)?;
        let socket_path = shared.options.socket.clone();
        if let Some(parent) = socket_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(&socket_path);
        let listener = UnixListener::bind(&socket_path)
            .map_err(|e| format!("无法监听 {}: {}", socket_path.display(), e))?;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("无法设置 socket 权限: {}", e))?;
        set_socket_owner(
            &socket_path,
            shared.options.owner_uid,
            shared.options.owner_gid,
        );
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("无法设置监听 socket 非阻塞: {}", e))?;

        unsafe {
            libc::signal(
                libc::SIGTERM,
                handle_signal as *const () as libc::sighandler_t,
            );
            libc::signal(
                libc::SIGINT,
                handle_signal as *const () as libc::sighandler_t,
            );
        }

        let _killed = shared.kill_stale_kernels();
        let _ = fs::remove_file(shared.options.pid_file());
        // 清理上次 helper 被强杀时可能遗留的临时配置副本。
        if let Some(parent) = socket_path.parent() {
            if let Ok(entries) = fs::read_dir(parent) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("cn.moncn.singbox.tun-config-")
                        && (name.ends_with(".json") || name.ends_with(".yaml"))
                    {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
        eprintln!(
            "[helper] listening on {} for uid {} (kernel {}, sha256 {})",
            socket_path.display(),
            shared.options.owner_uid,
            shared.options.kernel.display(),
            &shared.kernel_sha256[..12.min(shared.kernel_sha256.len())]
        );

        while !SHUTDOWN.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    let shared = Arc::clone(&shared);
                    std::thread::spawn(move || handle_connection(shared, stream));
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) => {
                    eprintln!("[helper] accept failed: {}", err);
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
        shared.stop_all();
        let _ = fs::remove_file(&socket_path);
        let _ = fs::remove_file(shared.options.pid_file());
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parse_rejects_root_owner() {
            let args = vec![
                "--serve".to_string(),
                "--owner-uid".to_string(),
                "0".to_string(),
            ];
            assert!(HelperOptions::parse(&args).is_err());
        }

        #[test]
        fn parse_reads_overrides() {
            let args = vec![
                "--serve".to_string(),
                "--socket".to_string(),
                "/tmp/x.sock".to_string(),
                "--owner-uid".to_string(),
                "501".to_string(),
                "--owner-gid".to_string(),
                "20".to_string(),
            ];
            let options = HelperOptions::parse(&args).unwrap();
            assert_eq!(options.socket, PathBuf::from("/tmp/x.sock"));
            assert_eq!(options.owner_uid, 501);
            assert_eq!(options.owner_gid, 20);
        }

        #[test]
        fn validate_paths_rejects_config_outside_workdir() {
            let root =
                std::env::temp_dir().join(format!("sbw-helper-paths-{}", std::process::id()));
            let work = root.join("work");
            let other = root.join("other");
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&work).unwrap();
            fs::create_dir_all(&other).unwrap();
            fs::write(work.join("config.json"), "{}").unwrap();
            fs::write(other.join("config.json"), "{}").unwrap();
            let kernel = work.join("sing-box");
            fs::write(&kernel, b"#!/bin/sh\n").unwrap();
            let options = HelperOptions {
                socket: root.join("h.sock"),
                owner_uid: euid().max(1),
                owner_gid: unsafe { libc::getegid() as u32 },
                kernel,
            };
            let shared = SharedState::new(options).unwrap();
            let request = Request {
                action: "start".to_string(),
                config_path: Some(other.join("config.json").to_string_lossy().to_string()),
                work_dir: Some(work.to_string_lossy().to_string()),
                kernel: None,
            };
            assert!(shared.validate_paths(&request).is_err());
            let ok_request = Request {
                action: "start".to_string(),
                config_path: Some(work.join("config.json").to_string_lossy().to_string()),
                work_dir: Some(work.to_string_lossy().to_string()),
                kernel: None,
            };
            assert!(shared.validate_paths(&ok_request).is_ok());
        }

        #[test]
        fn sanitized_config_forces_outputs_into_workdir() {
            let root =
                std::env::temp_dir().join(format!("sbw-helper-config-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            let kernel = root.join("sing-box");
            fs::write(&kernel, b"#!/bin/sh\n").unwrap();
            let config = root.join("config.json");
            fs::write(
                &config,
                r#"{"log":{"output":"/etc/evil.log"},"experimental":{"cache_file":{"path":"/etc/evil.db","enabled":true}}}"#,
            )
            .unwrap();
            let options = HelperOptions {
                socket: root.join("h.sock"),
                owner_uid: euid().max(1),
                owner_gid: unsafe { libc::getegid() as u32 },
                kernel,
            };
            let shared = SharedState::new(options).unwrap();
            let copy = shared
                .sanitized_config(&config, &root, 7, KernelKind::SingBox)
                .unwrap();
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(&copy).unwrap()).unwrap();
            assert_eq!(
                value["log"]["output"],
                root.join("sing-box.log").to_string_lossy().as_ref()
            );
            assert_eq!(
                value["experimental"]["cache_file"]["path"],
                root.join("cache.db").to_string_lossy().as_ref()
            );
            assert_eq!(value["experimental"]["cache_file"]["enabled"], true);
            let _ = fs::remove_dir_all(&root);
        }
    }
}
