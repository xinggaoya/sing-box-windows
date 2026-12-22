# Windows 高优先级开机启动（启动器服务）

参考 Wallpaper Engine 的架构：通过一个轻量的 Windows 服务（`SingBoxWindowsLauncher`）在用户登录（`WTS_SESSION_LOGON`）时立即把 GUI 拉进用户会话，避开 Windows 开机自启（`HKCU\...\Run`）的启动延迟。

## 职责边界

- 服务**只负责开机拉起 GUI**，内核生命周期仍由 GUI 管理（不做 TUN-11 的 B2 服务托管内核）。
- 不调整进程的 CPU 优先级。
- 启动器服务与 `HKCU\...\Run` 项严格互斥：开启服务后自动移除 Run 项；关闭服务后，若 `auto_start_app == true` 则自动恢复 Run 项。

## 二进制与 CLI 分流

不新建 crate，服务二进制是主程序 exe 的一份拷贝，安装到受保护目录：

```text
%ProgramFiles%\sing-box-windows-launcher\sing-box-windows-launcher.exe
```

（通过 `SHGetKnownFolderPath(FOLDERID_ProgramFiles)` 获取，目录名刻意与 MSI 默认目录 `Program Files\sing-box-windows` 区分开。）

`main.rs` 在进入 `app_lib::run()`（Tauri / single-instance 插件）**之前**分流以下参数：

- `--launcher-service`：SCM 服务入口（`windows-service` 0.8）。
- `--launcher-service-install --sid <SID> --exe <path> --prefs <path>`：提权 helper，安装/升级服务拷贝并写入 HKLM。
- `--launcher-service-uninstall --sid <SID|current> [--if-registered]`：提权 helper，注销指定用户；若已无任何注册用户则删除服务、注册表基键与安装目录。

Helper 退出码：`0` 成功，`2` 参数无效，`3` 复制失败，`4` SCM 失败，`5` 注册表失败，`6` 其他。

## 注册表布局（HKLM，普通用户可读）

```text
HKLM\SOFTWARE\cn.moncn.singbox\LauncherService
  InstalledVersion  REG_SZ  = CARGO_PKG_VERSION
  \Users\<SID>
    ExePath          REG_SZ  = 注册时 GUI 的 current_exe
    PreferencesPath  REG_SZ  = <app_data_dir>\startup_preferences.json
```

## 登录拉起时序与提权规则

1. 服务配置：`SERVICE_WIN32_OWN_PROCESS`、`AutoStart`（非 delayed）、`LocalSystem`、失败后 5 秒重启（最多 3 次）。
2. 接受控制码：`STOP | SHUTDOWN | SESSION_CHANGE`。
3. 收到 `SessionLogon` 后（或在开机 180 秒内启动时补扫 `WTSActive` 会话）：
   - 先派发 `spawn_launch_if_needed` 立即拉起当前会话，**不在登录拉起路径上等待失效用户清理**。
   - 失效用户注册清理（`ExePath` 不存在并在 `30s` 宽限期后复核仍不存在）在独立后台线程（`spawn_prune_check`）执行，避免某个其他账户的失效注册拖慢健康用户的登录拉起；若清理后无任何注册用户，后台线程发送 `ServiceEvent::SelfUninstall` 事件，主循环二次确认注册表仍为空后执行自卸载。
   - 按 `session_id` 在进程生命周期内去重（`SessionLogoff` 时移除）。
   - `WTSQueryUserToken` → 解析 SID → 读 `HKLM\...\Users\<SID>`。
   - 读取 `PreferencesPath`（最多重试 5 次，间隔 300ms）；文件缺失/不可读时按 `auto_start_app=true, tun_enabled=false` 处理。
   - 若 `auto_start_app == false` 或同会话已存在相同 exe 进程（不区分大小写，忽略 `\\?\` 前缀）→ 跳过。
   - 若 `tun_enabled == true`，尝试通过 `GetTokenInformation(TokenLinkedToken)` 获取管理员关联令牌并转为 Primary Token（标准用户账户没有关联管理员令牌，会自动降级为普通令牌启动，仍需手动授权）；并对复制出的主令牌校验并强制同步 `TokenSessionId`。
   - `CreateEnvironmentBlock` + `CreateProcessAsUserW` 在 `winsta0\default` 上拉起 `"<exe>" --autostart --launched-by-service`。
   - 拉起后观察子进程 60 秒；若创建失败或 60 秒内以非零退出码退出，按 `10s / 20s / 30s` 退避最多重试 3 次（退出码 `0` 视为正常退出不再重试）。
4. 服务状态判断 `needs_upgrade` 会同时检查服务 exe 是否存在、版本号以及已安装 exe 的 SHA-256（`InstalledExeSha256`），因此服务 exe 丢失或同版本重编译后设置页也会提示「修复」。
5. 服务日志单独写入 `%ProgramData%\sing-box-windows\launcher-service.log`（超过 1MB 时截断），不初始化全局 tracing subscriber。

## 安全说明

- **服务二进制必须位于受保护目录（Program Files）**：服务以 `LocalSystem` 运行，不可放在用户可写目录（如 NSIS 默认的 `%LOCALAPPDATA%`）。
- **GUI exe 不校验 SHA-256 哈希**：开启 TUN 时由服务使用用户的管理员关联令牌静默拉起 GUI，与「计划任务 + 最高权限」属于同一类安全模型（用户已确认接受，以换取应用内更新不失效的体验）。

## 卸载清理策略

- **NSIS 卸载 hook 已接入**（`src-tauri/windows/hooks.nsh`）：在 `NSIS_HOOK_PREUNINSTALL` 中按 `${If} $UpdateMode <> 1` 跳过升级场景，正常卸载时调用 `--launcher-service-uninstall --sid current --if-registered`（已注册时需一次 UAC）。
- **服务兜底自清理**：服务启动及处理 `SessionLogon` 时在后台线程检查每个已注册用户（不阻塞登录拉起）；若 `ExePath` 首次检查不存在且等待 `30s` 宽限期复核后仍不存在（不能要求父目录也不存在，因为 `%LOCALAPPDATA%\sing-box-windows` 同时是工作目录，卸载时会保留 `logs/` / `sing-box/` / `update.exe`），则删除该用户子键；最后一个用户被清理后由主循环二次确认并删除 HKLM 注册表基键、调用 `DeleteService`，再启动独立隐藏的 `cmd.exe` 进程延迟数秒执行 `rmdir /s /q` 清理 `%ProgramFiles%\sing-box-windows-launcher` 目录。卸载 helper（`run_uninstall`）也会先重试立即删除目录（最多 10 次，间隔 300ms），仅在仍被占用时启动后台延迟清理；**不再使用 `MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT)`**，避免卸载后立即重装时重启误删新拷贝的服务 exe。

## 手动验收清单

1. 设置页 → 基础 → 开机自启下开启「高优先级启动（Windows 服务）」→ 确认 UAC → `sc.exe query SingBoxWindowsLauncher` 为 `RUNNING`，且 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 对应项已移除。
2. 开启 TUN 后注销或重启再登录 → 托盘快速出现、GUI 已提权、TUN 直接可用、未弹 UAC。
3. 关闭 TUN 后注销或重启再登录 → GUI 以普通权限启动。
4. 保持子开关开启、关闭「开机自启」→ 注销或重启再登录 → GUI 不再启动。
5. 关闭子开关 → 确认 UAC → 服务被删除，且当 `auto_start_app == true` 时 Run 项已恢复。
6. 卸载应用后重启并确认服务与 `%ProgramFiles%\sing-box-windows-launcher` 已被自清理。
7. 极早登录时确认系统托盘图标正常显示（处理 `TaskbarCreated`）。

## 排障

- 服务日志 `C:\ProgramData\sing-box-windows\launcher-service.log` 为 UTF-8 编码，读取时请使用 `Get-Content -Encoding UTF8`。
- 日志出现 `跳过拉起: auto-start-disabled`，说明 `startup_preferences.json` 中的 `auto_start_app` 为 `false`。
- 如果 `startup_preferences.json` 里缺少 `tun_enabled` 字段，通常是共享同一数据目录（`%APPDATA%\cn.moncn.singbox`）的旧版本应用覆盖了配置与数据库：请先升级或卸载旧版本，再重新打开开关。
- 注册表里的 `ExePath` 应指向正式安装版 exe，而不是 `target\debug\` 下的开发版；可在设置页点击「修复」重新注册。
- 若日志显示 `已拉起 GUI ...` 但随后出现 `GUI 在 60s 内退出 ... exit_code=...`，说明 GUI 启动早期退出（退出码 `101` 通常为 Rust panic，`2` 为 Tauri build 错误）。请查看 `%LOCALAPPDATA%\sing-box-windows\logs\startup-crash.log` 获取同步写入的崩溃/构建错误详情。
- 登录极早时 `startup-crash.log` 可能记录 WebView2 `HRESULT(0x80070490)`（找不到元素），服务会在 `10s / 20s / 30s` 退避后自动重试拉起。
- 若系统事件日志出现 `Event 7000`（`SingBoxWindowsLauncher 服务启动失败: 系统找不到指定的文件`）且 `%ProgramFiles%\sing-box-windows-launcher\sing-box-windows-launcher.exe` 不存在，说明服务 exe 被旧版本的重启待删除队列或其他原因移除；打开设置页 → 基础 → 启动设置，会显示黄色「修复」按钮，点击重新安装即可。
