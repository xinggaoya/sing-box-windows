use crate::shared::utils::log_util;
use shared::storage::enhanced_storage_service::EnhancedStorageService;
use std::sync::Arc;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
use tokio::sync::OnceCell;

// 桌面与安卓共用层（子项目②起安卓端直接引用）
pub mod shared;
// 桌面专属层
pub mod desktop;
// 应用常量（两端共用）
pub mod constants;
// sing-box 1.14+ 官方 gRPC API 客户端（独立 crate `singbox-api`）
pub use singbox_api;

#[derive(Debug, Clone, Copy)]
struct StartupLaunchContext {
    should_start_hidden: bool,
    should_start_lightweight: bool,
    close_behavior: crate::desktop::tray::TrayCloseBehavior,
}

fn resolve_startup_launch_context<R: tauri::Runtime>(app: &tauri::App<R>) -> StartupLaunchContext {
    let args: Vec<String> = std::env::args().collect();
    let launched_via_autostart = args
        .iter()
        .any(|arg| arg == "--autostart" || arg == "--hide");
    let startup_preferences =
        crate::shared::storage::enhanced_storage_service::read_startup_preferences_sync(
            app.handle(),
        );
    let close_behavior =
        crate::desktop::tray::TrayCloseBehavior::from_raw(&startup_preferences.tray_close_behavior);
    let should_start_hidden =
        launched_via_autostart && startup_preferences.auto_hide_to_tray_on_autostart;

    StartupLaunchContext {
        should_start_hidden,
        should_start_lightweight: should_start_hidden
            && close_behavior == crate::desktop::tray::TrayCloseBehavior::Lightweight,
        close_behavior,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 准备日志 sink（日志目录 + 非阻塞文件 writer）
    let log_sink = log_util::create_log_sink();

    // 安装全局 fmt subscriber（文件 + 控制台）
    log_util::install_direct_subscriber(log_sink.as_ref());

    // 日志目录，供后续定时清理使用
    let log_dir = log_util::current_log_dir();
    log_util::announce_log_dir();

    let builder = tauri::Builder::default();
    builder
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }

            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(err) = crate::desktop::tray::close_main_window(window.app_handle()) {
                    tracing::warn!("拦截主窗口关闭事件失败: {}", err);
                }
            }
        })
        .plugin(tauri_plugin_websocket::init())
        .plugin(tauri_plugin_os::init()) // 添加 OS 信息插件
        .plugin(tauri_plugin_opener::init()) // 统一打开外部版本页面
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            // 已有实例正在运行时的处理
            tracing::info!("应用已在运行中: {:?}, {:?}", argv, cwd);
            // 让已运行的实例窗口显示到前台
            show_window(app);
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        // 浏览器调试桥：让普通浏览器直连运行中的真实后端（release 构建自动跳过）
        .plugin(tauri_plugin_web_dev_bridge::Builder::new().build())
        .setup(move |app| {
            // 窗口按钮由系统提供（macOS 红绿灯）还是需要前端自绘：按窗口**实际**
            // 的装饰状态判定 —— macOS 的原生 Overlay 标题栏由构建期配置
            // `tauri.macos.conf.json` 决定（运行时切换样式有 GCD 延迟生效的竞态，
            // 详见 desktop/system/window_chrome.rs 的模块注释）。
            // 必须在调试桥启动之前注册状态：否则外部浏览器可能先于状态就绪发起调用。
            let chrome_mode = app
                .get_webview_window("main")
                .map(|window| {
                    crate::desktop::system::window_chrome::detect_window_control_mode(&window)
                })
                .unwrap_or(crate::desktop::system::window_chrome::WindowControlMode::Custom);
            app.manage(crate::desktop::system::window_chrome::WindowChromeState { mode: chrome_mode });

            // 调试桥必须在 setup 钩子里启动：`App<Wry>::invoke_key()`（合成 IPC 消息的必备
            // 参数）只在桌面运行时的 `App` 上公开，且此时窗口/webview 已创建完毕。
            tauri_plugin_web_dev_bridge::start(app)?;

            // if cfg!(debug_assertions) {
            //     app.handle().plugin(
            //         tauri_plugin_log::Builder::default()
            //             .level("debug")
            //             .build(),
            //     )?;
            // }
            let startup_context = resolve_startup_launch_context(app);
            crate::desktop::tray::apply_startup_preferences(
                startup_context.close_behavior,
                !startup_context.should_start_hidden,
            );

            if startup_context.should_start_hidden {
                if let Some(window) = app.get_webview_window("main") {
                    if let Err(err) = window.hide() {
                        tracing::warn!("启动时隐藏主窗口失败: {}", err);
                    }
                } else {
                    tracing::warn!("启动时未找到 main 窗口");
                }
            }

            if let Err(err) = crate::desktop::tray::init_tray(app.handle()) {
                tracing::error!("初始化托盘失败: {}", err);
            }

            // 启动日志目录定时清理
            if let Some(dir) = log_dir.clone() {
                // 后台清理日志，不阻塞应用启动
                log_util::spawn_log_cleanup_task(dir);
            }

            // 平台能力注入：共享层通过这两个 trait 与平台解耦。
            // - KernelRuntime：内核怎么跑（桌面端 = 外置进程；安卓端 = 进程内 libbox）
            // - OsProxyController：系统代理怎么开关（安卓端为空实现）
            // 必须在任何共享层业务被调用之前注册。
            app.manage(
                Arc::new(crate::desktop::kernel_runtime::DesktopKernelRuntime)
                    as crate::shared::system::kernel_runtime::SharedKernelRuntime,
            );
            app.manage(
                Arc::new(crate::desktop::inbound_writer::DesktopOsProxyController)
                    as crate::shared::system::os_proxy::SharedOsProxyController,
            );

            // 重新启用增强版存储服务（数据库）
            let enhanced_storage: Arc<OnceCell<Arc<EnhancedStorageService>>> =
                Arc::new(OnceCell::const_new());
            app.manage(enhanced_storage);

            // 异步初始化数据库服务（单例）
            let app_handle = app.handle().clone();
            let should_start_lightweight = startup_context.should_start_lightweight;
            let storage_cell_state = app.state::<Arc<OnceCell<Arc<EnhancedStorageService>>>>();
            let storage_cell = Arc::clone(&*storage_cell_state);
            tauri::async_runtime::spawn(async move {
                if let Err(e) = storage_cell
                    .get_or_try_init(|| async {
                        EnhancedStorageService::new(&app_handle).await.map(Arc::new)
                    })
                    .await
                {
                    // 数据库是整个应用的数据根，初始化失败后后续所有启动步骤都被跳过。
                    // 这里必须把原因写清楚（含路径与底层错误），否则线上只能观察到
                    // “启动后没有任何反应”而无从排查。
                    tracing::error!(
                        "❌ 增强存储服务初始化失败，已跳过启动恢复/内核自动管理/后台任务/订阅自动更新: {}",
                        e
                    );
                    return;
                }

                tracing::info!("✅ 增强存储服务初始化成功");

                match crate::shared::system::startup_restore_service::prepare_startup_restore(
                    &app_handle,
                )
                .await
                {
                    Ok(Some(active_config_path)) => {
                        tracing::info!(
                            "启动恢复已确认生效配置路径: {}",
                            active_config_path
                        );
                    }
                    Ok(None) => {
                        tracing::info!("启动恢复未解析到活动配置路径，将继续使用默认配置");
                    }
                    Err(err) => {
                        tracing::warn!("启动恢复准备失败，将继续沿用现有配置: {}", err);
                    }
                }

                // 启动时清理可能残留的内核进程，避免复用非本程序启动的内核实例。
                if let Err(e) = crate::desktop::process::manager::ProcessManager::new()
                    .kill_existing_processes(Some(&app_handle))
                    .await
                {
                    tracing::warn!("启动时清理内核进程失败: {}", e);
                }

                // 1.14 rule-set 本地缓存：初始化目录 + 后台预热（离线冷启动兜底，不阻塞启动）
                crate::shared::system::rule_set_cache_service::init_cache_dir(&app_handle);
                crate::shared::system::rule_set_cache_service::spawn_warm_task(app_handle.clone());

                // 应用升级后：尝试刷新当前活动订阅一次，尽量在首次拉起内核前完成配置迁移。
                crate::shared::system::startup_refresh_service::start_upgrade_subscription_refresh(
                    &app_handle,
                )
                .await;

                // 后端启动后立即尝试自动管理内核（尊重 auto_start_kernel 设置）
                crate::desktop::kernel_auto_manage::auto_manage_with_saved_config(
                    &app_handle,
                    false,
                    "app-start",
                )
                .await;

                if let Err(err) =
                    crate::desktop::tray::refresh_runtime_state_from_backend(&app_handle, true).await
                {
                    tracing::warn!("启动阶段刷新托盘运行态失败: {}", err);
                }

                // 启动后台任务（自动更新检查、健康巡检等）
                crate::desktop::system::background_tasks::start_background_tasks(&app_handle).await;
                // 启动订阅自动刷新
                crate::shared::subscription::subscription_service::auto_update::start_subscription_auto_update(
                    &app_handle,
                )
                .await;

                if should_start_lightweight {
                    if let Err(err) =
                        crate::desktop::tray::enter_startup_background_mode(&app_handle, true)
                    {
                        tracing::warn!("开机自启轻量模式进入失败: {}", err);
                    } else if let Err(err) =
                        crate::desktop::tray::refresh_runtime_state_from_backend(&app_handle, true)
                            .await
                    {
                        tracing::warn!("轻量模式启动后刷新托盘失败: {}", err);
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Enhanced Storage service commands (数据库)
            crate::shared::storage::enhanced_storage_service::db_get_app_config,
            crate::shared::storage::enhanced_storage_service::db_save_app_config,
            crate::shared::storage::enhanced_storage_service::db_get_theme_config,
            crate::shared::storage::enhanced_storage_service::db_save_theme_config,
            crate::shared::storage::enhanced_storage_service::db_get_locale_config,
            crate::shared::storage::enhanced_storage_service::db_save_locale_config,
            crate::shared::storage::enhanced_storage_service::db_get_window_config,
            crate::shared::storage::enhanced_storage_service::db_save_window_config,
            crate::shared::storage::enhanced_storage_service::db_get_update_config,
            crate::shared::storage::enhanced_storage_service::db_save_update_config,
            crate::shared::storage::enhanced_storage_service::db_get_subscriptions,
            crate::shared::storage::enhanced_storage_service::db_save_subscriptions,
            crate::shared::storage::enhanced_storage_service::db_get_active_subscription_index,
            crate::shared::storage::enhanced_storage_service::db_save_active_subscription_index,
            // Core - Kernel service commands (legacy)
            // Core - Kernel service commands (legacy)
            crate::desktop::kernel_service::download::download_kernel,
            crate::desktop::kernel_service::import::pick_kernel_import_file,
            crate::desktop::kernel_service::import::import_kernel_executable,
            crate::desktop::kernel_service::versioning::get_latest_kernel_version_cmd,
            crate::desktop::kernel_service::versioning::get_kernel_releases_cmd,
            crate::desktop::kernel_service::versioning::check_kernel_version,
            crate::shared::system::kernel_installation::get_kernel_installation,
            crate::desktop::kernel_service::status::is_kernel_running,
            crate::desktop::kernel_service::status::get_system_uptime,
            // Core - Kernel service commands (enhanced)
            crate::desktop::kernel_service::runtime::kernel_start_enhanced,
            crate::desktop::kernel_service::runtime::kernel_stop_enhanced,
            crate::desktop::kernel_service::runtime::kernel_restart_fast,
            crate::desktop::kernel_service::status::kernel_check_health,
            crate::desktop::kernel_auto_manage::kernel_auto_manage,
            crate::desktop::kernel_service::runtime::apply_proxy_settings,
            // Core - gRPC API 交互（sing-box 1.14+ 官方 type: api）
            crate::shared::proxy_service::grpc_bridge::get_kernel_version,
            crate::shared::proxy_service::status::kernel_get_status_enhanced_v2,
            crate::shared::proxy_service::grpc_bridge::get_groups,
            crate::shared::proxy_service::grpc_bridge::select_outbound,
            crate::shared::proxy_service::grpc_bridge::url_test,
            crate::shared::proxy_service::grpc_bridge::close_all_connections,
            crate::shared::proxy_service::grpc_bridge::close_connection,
            crate::shared::proxy_service::grpc_bridge::get_clash_mode_status,
            crate::shared::proxy_service::grpc_bridge::set_clash_mode,
            crate::shared::proxy_service::grpc_bridge::set_group_expand,
            crate::shared::proxy_service::grpc_bridge::get_started_at,
            // sing-box 1.14+ 新增 gRPC 桥接
            crate::shared::proxy_service::grpc_bridge::get_outbounds,
            crate::shared::proxy_service::grpc_bridge::get_deprecated_warnings,
            crate::shared::proxy_service::grpc_bridge::probe_service_status,
            crate::shared::proxy_service::status::network_quality_test,
            // Network - Subscription service commands
            crate::shared::subscription::subscription_service::download_subscription,
            crate::shared::subscription::subscription_service::add_manual_subscription,
            crate::shared::subscription::subscription_service::get_current_config,
            crate::shared::subscription::subscription_service::set_active_config_path,
            crate::shared::subscription::subscription_service::delete_subscription_config,
            crate::shared::subscription::subscription_service::rollback_subscription_config,
            crate::shared::subscription::subscription_service::toggle_proxy_mode,
            crate::shared::subscription::subscription_service::get_current_proxy_mode,
            // System - System service commands
            crate::desktop::system::system_service::check_admin,
            crate::desktop::system::window_chrome::get_window_control_mode,
            crate::desktop::system::system_service::restart_as_admin,
            crate::desktop::system::system_service::check_network_connectivity,
            crate::desktop::system::system_service::wait_for_network_ready,
            crate::desktop::system::system_service::open_devtools,
            crate::shared::system::backup_service::backup_export_snapshot,
            crate::shared::system::backup_service::backup_import_snapshot,
            // System - Sudo service commands (Linux/macOS TUN 提权)
            crate::desktop::system::sudo_service::sudo_password_status,
            crate::desktop::system::sudo_service::sudo_set_password,
            crate::desktop::system::sudo_service::sudo_clear_password,
            // System - Update service commands
            crate::desktop::system::update_service::check_update,
            crate::desktop::system::update_service::download_update,
            crate::desktop::system::update_service::download_and_install_update,
            crate::desktop::system::update_service::get_platform_info,
            crate::desktop::system::update_service::get_detailed_platform_info,
            // System - Config service commands
            crate::shared::system::config_service::update_singbox_ports,
            // Core - Proxy service commands（inbound 写入 + 自定义规则）
            crate::desktop::inbound_writer::set_system_proxy,
            crate::desktop::inbound_writer::set_manual_proxy,
            crate::desktop::inbound_writer::set_tun_proxy,
            crate::desktop::inbound_writer::toggle_ip_version,
            crate::shared::proxy_service::grpc_bridge::get_api_token,
            // 自定义规则 CRUD（issue #62）
            crate::shared::proxy_service::custom_rule_crud::list_custom_rules,
            crate::shared::proxy_service::custom_rule_crud::add_custom_rule,
            crate::shared::proxy_service::custom_rule_crud::update_custom_rule,
            crate::shared::proxy_service::custom_rule_crud::delete_custom_rule,
            crate::shared::proxy_service::custom_rule_crud::toggle_custom_rule,
            // 运行时路由规则（读活动配置文件的 route.rules；内核 gRPC 无 GetRules）
            crate::shared::proxy_service::route_rule_reader::get_route_rules,
            // Tray commands
            crate::desktop::tray::commands::tray_sync_state,
            crate::desktop::tray::commands::tray_set_last_visible_route,
            crate::desktop::tray::commands::tray_show_main_window,
            crate::desktop::tray::commands::tray_hide_main_window,
            crate::desktop::tray::commands::tray_close_main_window,
            crate::desktop::tray::commands::tray_consume_pending_restore_route,
            crate::desktop::tray::commands::tray_consume_pending_proxy_toggle,
            crate::desktop::tray::commands::tray_request_app_exit,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_, event| {
            if let RunEvent::ExitRequested { api, .. } = event {
                if crate::desktop::tray::should_prevent_exit() {
                    tracing::info!("主窗口已销毁，保留托盘与后台任务，阻止应用退出");
                    api.prevent_exit();
                }
            }
        });
}

#[allow(dead_code)]
fn show_window(app: &AppHandle) {
    if let Err(err) = crate::desktop::tray::show_main_window(app, true) {
        tracing::warn!("通过托盘服务恢复窗口失败，回退为旧逻辑: {}", err);
        let windows = app.webview_windows();
        if let Some(window) = windows.values().next() {
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
}
