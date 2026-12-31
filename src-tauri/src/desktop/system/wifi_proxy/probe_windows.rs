//! Windows 原生 WLAN API 封装（动态加载 `wlanapi.dll`）。
//!
//! ## 为什么动态加载而不是静态链接
//!
//! Windows Server 或未安装「无线 LAN 服务」组件的精简版 Windows 上可能不存在 `wlanapi.dll`。
//! 若静态链接 `wlanapi`，整个主程序在启动加载阶段就会因缺 DLL 直接闪退。
//! 改为 `LoadLibraryW("wlanapi.dll")` + `GetProcAddress` 后：
//! - 缺失 `wlanapi.dll` 的机器仍正常启动，仅上报 `WifiProbeState::Unavailable`；
//! - 无需拉入 `windows` crate 的庞大 `Win32_NetworkManagement_WiFi` feature。
//!
//! ## 回调线程安全约定
//!
//! Microsoft 文档明确要求 **不得** 在 `WLAN_NOTIFICATION_CALLBACK` 内调用
//! `WlanQueryInterface` / `WlanEnumInterfaces` / `WlanCloseHandle`（可能死锁）。
//! 因此回调只做事件码过滤并 `try_send` 一条轻量信号，真正的查询在独立阻塞线程中执行；
//! 注销订阅时按顺序先 `WlanRegisterNotification(NONE)`（等待在途回调退出），
//! 再 `WlanCloseHandle`，最后释放回调上下文内存，确保零悬垂指针。

use super::probe::{decode_dot11_ssid, decode_utf16_nul, WifiChangeSignal, WifiProbeSnapshot};
use singbox_core::model::wifi_proxy::WifiProbeState;
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;
use tokio::sync::mpsc;
use tracing::{debug, warn};

const ERROR_SUCCESS: u32 = 0;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
const ERROR_NOT_FOUND: u32 = 1168;
const RPC_S_SERVER_UNAVAILABLE: u32 = 1722;
const ERROR_INVALID_STATE: u32 = 5023;

const WLAN_CLIENT_VERSION_VISTA: u32 = 2;
const WLAN_INTERFACE_STATE_CONNECTED: u32 = 1;
const WLAN_INTF_OPCODE_CURRENT_CONNECTION: u32 = 7;

const WLAN_NOTIFICATION_SOURCE_NONE: u32 = 0;
const L2_NOTIFICATION_SOURCE_WLAN_ACM: u32 = 0x0000_0008;

const WLAN_NOTIFICATION_ACM_CONNECTION_COMPLETE: u32 = 10;
const WLAN_NOTIFICATION_ACM_INTERFACE_ARRIVAL: u32 = 13;
const WLAN_NOTIFICATION_ACM_INTERFACE_REMOVAL: u32 = 14;
const WLAN_NOTIFICATION_ACM_PROFILE_CHANGE: u32 = 15;
const WLAN_NOTIFICATION_ACM_PROFILE_NAME_CHANGE: u32 = 16;
const WLAN_NOTIFICATION_ACM_NETWORK_NOT_AVAILABLE: u32 = 18;
const WLAN_NOTIFICATION_ACM_DISCONNECTED: u32 = 21;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Dot11Ssid {
    u_ssid_length: u32,
    uc_ssid: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WlanInterfaceInfo {
    interface_guid: Guid,
    str_interface_description: [u16; 256],
    is_state: u32,
}

#[repr(C)]
struct WlanInterfaceInfoList {
    dw_number_of_items: u32,
    dw_index: u32,
    interface_info: [WlanInterfaceInfo; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WlanProfileInfo {
    str_profile_name: [u16; 256],
    dw_flags: u32,
}

#[repr(C)]
struct WlanProfileInfoList {
    dw_number_of_items: u32,
    dw_index: u32,
    profile_info: [WlanProfileInfo; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WlanAssociationAttributes {
    dot11_ssid: Dot11Ssid,
    dot11_bss_type: u32,
    dot11_bssid: [u8; 6],
    dot11_phy_type: u32,
    u_dot11_phy_index: u32,
    wlan_signal_quality: u32,
    ul_rx_rate: u32,
    ul_tx_rate: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WlanSecurityAttributes {
    b_security_enabled: i32,
    b_onex_enabled: i32,
    dot11_auth_algorithm: u32,
    dot11_cipher_algorithm: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WlanConnectionAttributes {
    is_state: u32,
    wlan_connection_mode: u32,
    str_profile_name: [u16; 256],
    wlan_association_attributes: WlanAssociationAttributes,
    wlan_security_attributes: WlanSecurityAttributes,
}

#[repr(C)]
struct WlanNotificationData {
    notification_source: u32,
    notification_code: u32,
    interface_guid: Guid,
    dw_data_size: u32,
    p_data: *mut c_void,
}

type WlanNotificationCallback =
    unsafe extern "system" fn(data: *mut WlanNotificationData, context: *mut c_void);

type WlanOpenHandleFn = unsafe extern "system" fn(
    dw_client_version: u32,
    p_reserved: *const c_void,
    pdw_negotiated_version: *mut u32,
    ph_client_handle: *mut *mut c_void,
) -> u32;

type WlanCloseHandleFn =
    unsafe extern "system" fn(h_client_handle: *mut c_void, p_reserved: *const c_void) -> u32;

type WlanFreeMemoryFn = unsafe extern "system" fn(p_memory: *mut c_void);

type WlanEnumInterfacesFn = unsafe extern "system" fn(
    h_client_handle: *mut c_void,
    p_reserved: *const c_void,
    pp_interface_list: *mut *mut WlanInterfaceInfoList,
) -> u32;

type WlanQueryInterfaceFn = unsafe extern "system" fn(
    h_client_handle: *mut c_void,
    p_interface_guid: *const Guid,
    op_code: u32,
    p_reserved: *const c_void,
    pdw_data_size: *mut u32,
    pp_data: *mut *mut c_void,
    p_wlan_opcode_value_type: *mut u32,
) -> u32;

type WlanGetProfileListFn = unsafe extern "system" fn(
    h_client_handle: *mut c_void,
    p_interface_guid: *const Guid,
    p_reserved: *const c_void,
    pp_profile_list: *mut *mut WlanProfileInfoList,
) -> u32;

type WlanRegisterNotificationFn = unsafe extern "system" fn(
    h_client_handle: *mut c_void,
    dw_notif_source: u32,
    b_ignore_duplicate: i32,
    func_callback: Option<WlanNotificationCallback>,
    p_callback_context: *const c_void,
    p_reserved: *const c_void,
    pdw_prev_notif_source: *mut u32,
) -> u32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
    fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
}

struct WlanApi {
    open_handle: WlanOpenHandleFn,
    close_handle: WlanCloseHandleFn,
    free_memory: WlanFreeMemoryFn,
    enum_interfaces: WlanEnumInterfacesFn,
    query_interface: WlanQueryInterfaceFn,
    get_profile_list: WlanGetProfileListFn,
    register_notification: WlanRegisterNotificationFn,
}

// 函数指针在整个进程生命周期内保持有效（DLL 不卸载），跨线程只读安全。
unsafe impl Send for WlanApi {}
unsafe impl Sync for WlanApi {}

static WLAN_API: OnceLock<Option<WlanApi>> = OnceLock::new();

unsafe fn load_symbol<T: Copy>(module: *mut c_void, name: &[u8]) -> Option<T> {
    let raw = GetProcAddress(module, name.as_ptr());
    if raw.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&raw))
    }
}

fn load_wlan_api() -> Option<&'static WlanApi> {
    WLAN_API
        .get_or_init(|| {
            let dll_name: Vec<u16> = "wlanapi.dll\0".encode_utf16().collect();
            // SAFETY: 传入 NUL 结尾的宽字符串加载系统 DLL；若符号解析失败则立即 FreeLibrary。
            unsafe {
                let module = LoadLibraryW(dll_name.as_ptr());
                if module.is_null() {
                    debug!("wlanapi.dll 不可用（可能未安装无线局域网服务）");
                    return None;
                }

                let loaded = (|| -> Option<WlanApi> {
                    Some(WlanApi {
                        open_handle: load_symbol(module, b"WlanOpenHandle\0")?,
                        close_handle: load_symbol(module, b"WlanCloseHandle\0")?,
                        free_memory: load_symbol(module, b"WlanFreeMemory\0")?,
                        enum_interfaces: load_symbol(module, b"WlanEnumInterfaces\0")?,
                        query_interface: load_symbol(module, b"WlanQueryInterface\0")?,
                        get_profile_list: load_symbol(module, b"WlanGetProfileList\0")?,
                        register_notification: load_symbol(module, b"WlanRegisterNotification\0")?,
                    })
                })();

                if loaded.is_none() {
                    warn!("wlanapi.dll 已加载但缺少所需导出符号");
                    FreeLibrary(module);
                }

                loaded
            }
        })
        .as_ref()
}

struct WlanClientHandle {
    api: &'static WlanApi,
    handle: *mut c_void,
}

impl WlanClientHandle {
    fn open(api: &'static WlanApi) -> Result<Self, u32> {
        let mut negotiated: u32 = 0;
        let mut handle: *mut c_void = ptr::null_mut();
        // SAFETY: 指针均指向有效栈变量，返回 ERROR_SUCCESS 时 handle 有效并由 Drop 回收。
        let code = unsafe {
            (api.open_handle)(
                WLAN_CLIENT_VERSION_VISTA,
                ptr::null(),
                &mut negotiated,
                &mut handle,
            )
        };
        if code == ERROR_SUCCESS && !handle.is_null() {
            Ok(Self { api, handle })
        } else {
            Err(code)
        }
    }
}

impl Drop for WlanClientHandle {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: handle 由 WlanOpenHandle 成功返回且只关闭一次。
            unsafe {
                let _ = (self.api.close_handle)(self.handle, ptr::null());
            }
            self.handle = ptr::null_mut();
        }
    }
}

struct WlanMemoryGuard<T> {
    api: &'static WlanApi,
    ptr: *mut T,
}

impl<T> WlanMemoryGuard<T> {
    fn new(api: &'static WlanApi, ptr: *mut T) -> Self {
        Self { api, ptr }
    }
}

impl<T> Drop for WlanMemoryGuard<T> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: ptr 由 WlanEnumInterfaces / WlanQueryInterface / WlanGetProfileList 分配。
            unsafe {
                (self.api.free_memory)(self.ptr.cast::<c_void>());
            }
            self.ptr = ptr::null_mut();
        }
    }
}

fn collect_saved_profiles(
    api: &'static WlanApi,
    handle: *mut c_void,
    guid: &Guid,
    out: &mut BTreeSet<String>,
) {
    let mut profile_list_ptr: *mut WlanProfileInfoList = ptr::null_mut();
    // SAFETY: 传入有效句柄与接口 GUID，返回的缓冲区交由 WlanMemoryGuard 释放。
    let code = unsafe { (api.get_profile_list)(handle, guid, ptr::null(), &mut profile_list_ptr) };
    if code != ERROR_SUCCESS || profile_list_ptr.is_null() {
        return;
    }
    let _guard = WlanMemoryGuard::new(api, profile_list_ptr);

    // SAFETY: profile_list_ptr 非空且由 WlanGetProfileList 按 dw_number_of_items 连续分配。
    unsafe {
        let count = (*profile_list_ptr).dw_number_of_items as usize;
        let first = ptr::addr_of!((*profile_list_ptr).profile_info[0]);
        for idx in 0..count {
            let item = &*first.add(idx);
            if let Some(name) = decode_utf16_nul(&item.str_profile_name) {
                out.insert(name);
            }
        }
    }
}

fn query_connected_ssid(
    api: &'static WlanApi,
    handle: *mut c_void,
    guid: &Guid,
) -> Result<Option<String>, u32> {
    let mut data_size: u32 = 0;
    let mut data_ptr: *mut c_void = ptr::null_mut();
    let mut opcode_value_type: u32 = 0;

    // SAFETY: 传入有效句柄与接口 GUID；成功时 data_ptr 由 WlanMemoryGuard 释放。
    let code = unsafe {
        (api.query_interface)(
            handle,
            guid,
            WLAN_INTF_OPCODE_CURRENT_CONNECTION,
            ptr::null(),
            &mut data_size,
            &mut data_ptr,
            &mut opcode_value_type,
        )
    };

    if code != ERROR_SUCCESS {
        return Err(code);
    }
    if data_ptr.is_null() {
        return Ok(None);
    }

    let _guard = WlanMemoryGuard::new(api, data_ptr);
    if (data_size as usize) < std::mem::size_of::<WlanConnectionAttributes>() {
        return Ok(None);
    }

    // SAFETY: 已校验 data_size 覆盖完整 WlanConnectionAttributes。
    let attrs = unsafe { &*(data_ptr.cast::<WlanConnectionAttributes>()) };
    if attrs.is_state != WLAN_INTERFACE_STATE_CONNECTED {
        return Ok(None);
    }

    let dot11 = &attrs.wlan_association_attributes.dot11_ssid;
    let ssid = decode_dot11_ssid(dot11.u_ssid_length, &dot11.uc_ssid)
        .or_else(|| decode_utf16_nul(&attrs.str_profile_name));
    Ok(ssid)
}

/// 阻塞探测 Windows 当前 Wi-Fi 连接状态及已保存配置名称。
pub fn probe_wifi_blocking(include_saved: bool) -> WifiProbeSnapshot {
    let Some(api) = load_wlan_api() else {
        return WifiProbeSnapshot {
            state: WifiProbeState::Unavailable,
            current_ssid: None,
            saved_ssids: Vec::new(),
            message: Some("未检测到 wlanapi.dll（系统可能未启用无线局域网服务）".to_string()),
        };
    };

    let client = match WlanClientHandle::open(api) {
        Ok(client) => client,
        Err(ERROR_ACCESS_DENIED) => {
            return WifiProbeSnapshot {
                state: WifiProbeState::AccessDenied,
                current_ssid: None,
                saved_ssids: Vec::new(),
                message: Some(
                    "无法访问 Windows WLAN 接口（ERROR_ACCESS_DENIED），请检查系统位置权限"
                        .to_string(),
                ),
            };
        }
        Err(ERROR_SERVICE_NOT_ACTIVE | RPC_S_SERVER_UNAVAILABLE) => {
            return WifiProbeSnapshot {
                state: WifiProbeState::Unavailable,
                current_ssid: None,
                saved_ssids: Vec::new(),
                message: Some("WLAN AutoConfig (WlanSvc) 服务未运行".to_string()),
            };
        }
        Err(code) => {
            return WifiProbeSnapshot {
                state: WifiProbeState::Unavailable,
                current_ssid: None,
                saved_ssids: Vec::new(),
                message: Some(format!("打开 Windows WLAN 句柄失败（错误码 {}）", code)),
            };
        }
    };

    let mut list_ptr: *mut WlanInterfaceInfoList = ptr::null_mut();
    // SAFETY: 有效句柄枚举接口，缓冲区由 WlanMemoryGuard 释放。
    let enum_code = unsafe { (api.enum_interfaces)(client.handle, ptr::null(), &mut list_ptr) };
    if enum_code != ERROR_SUCCESS || list_ptr.is_null() {
        let state = if enum_code == ERROR_ACCESS_DENIED {
            WifiProbeState::AccessDenied
        } else {
            WifiProbeState::Unavailable
        };
        return WifiProbeSnapshot {
            state,
            current_ssid: None,
            saved_ssids: Vec::new(),
            message: Some(format!("枚举无线网卡失败（错误码 {}）", enum_code)),
        };
    }
    let _list_guard = WlanMemoryGuard::new(api, list_ptr);

    let count = unsafe { (*list_ptr).dw_number_of_items as usize };
    if count == 0 {
        return WifiProbeSnapshot {
            state: WifiProbeState::Unavailable,
            current_ssid: None,
            saved_ssids: Vec::new(),
            message: Some("未检测到可用无线网卡".to_string()),
        };
    }

    let mut saved = BTreeSet::new();
    let mut connected_ssid: Option<String> = None;
    let mut saw_access_denied = false;

    // SAFETY: list_ptr 非空且连续包含 count 个 WlanInterfaceInfo。
    unsafe {
        let first = ptr::addr_of!((*list_ptr).interface_info[0]);
        for idx in 0..count {
            let iface = &*first.add(idx);
            if include_saved {
                collect_saved_profiles(api, client.handle, &iface.interface_guid, &mut saved);
            }

            if connected_ssid.is_none() && iface.is_state == WLAN_INTERFACE_STATE_CONNECTED {
                match query_connected_ssid(api, client.handle, &iface.interface_guid) {
                    Ok(Some(ssid)) => connected_ssid = Some(ssid),
                    Ok(None) => {}
                    Err(ERROR_ACCESS_DENIED) => saw_access_denied = true,
                    Err(ERROR_INVALID_STATE | ERROR_NOT_FOUND) => {}
                    Err(code) => {
                        debug!("查询无线接口当前连接失败（错误码 {}）", code);
                    }
                }
            }
        }
    }

    let saved_ssids: Vec<String> = saved.into_iter().collect();

    if let Some(ssid) = connected_ssid {
        WifiProbeSnapshot {
            state: WifiProbeState::Connected,
            current_ssid: Some(ssid),
            saved_ssids,
            message: None,
        }
    } else if saw_access_denied {
        WifiProbeSnapshot {
            state: WifiProbeState::AccessDenied,
            current_ssid: None,
            saved_ssids,
            message: Some(
                "Windows 拒绝读取当前 Wi-Fi SSID（ERROR_ACCESS_DENIED），请在系统「隐私和安全性 → 位置」中允许桌面应用访问位置".to_string(),
            ),
        }
    } else {
        WifiProbeSnapshot {
            state: WifiProbeState::Disconnected,
            current_ssid: None,
            saved_ssids,
            message: None,
        }
    }
}

struct NotificationContext {
    tx: mpsc::Sender<WifiChangeSignal>,
}

unsafe extern "system" fn wlan_notification_callback(
    data: *mut WlanNotificationData,
    context: *mut c_void,
) {
    if data.is_null() || context.is_null() {
        return;
    }

    let notif = &*data;
    if notif.notification_source != L2_NOTIFICATION_SOURCE_WLAN_ACM {
        return;
    }

    let signal = match notif.notification_code {
        WLAN_NOTIFICATION_ACM_CONNECTION_COMPLETE => WifiChangeSignal::Connected,
        WLAN_NOTIFICATION_ACM_DISCONNECTED | WLAN_NOTIFICATION_ACM_NETWORK_NOT_AVAILABLE => {
            WifiChangeSignal::Disconnected
        }
        WLAN_NOTIFICATION_ACM_INTERFACE_ARRIVAL
        | WLAN_NOTIFICATION_ACM_INTERFACE_REMOVAL
        | WLAN_NOTIFICATION_ACM_PROFILE_CHANGE
        | WLAN_NOTIFICATION_ACM_PROFILE_NAME_CHANGE => WifiChangeSignal::TopologyChanged,
        _ => return,
    };

    let ctx = &*(context.cast::<NotificationContext>());
    // 使用 try_send 永不阻塞系统 WLAN RPC 回调线程；通道满说明已有待处理刷新。
    let _ = ctx.tx.try_send(signal);
}

/// 原生 WLAN 事件通知订阅句柄。
pub struct WlanNotificationSubscription {
    api: &'static WlanApi,
    handle: *mut c_void,
    context: *mut NotificationContext,
}

// 仅由后台监听单任务独占持有并在停止时注销释放。
unsafe impl Send for WlanNotificationSubscription {}

impl WlanNotificationSubscription {
    pub fn open(tx: mpsc::Sender<WifiChangeSignal>) -> Result<Self, String> {
        let api = load_wlan_api().ok_or_else(|| "wlanapi.dll 不可用".to_string())?;
        let mut client = WlanClientHandle::open(api)
            .map_err(|code| format!("打开 WLAN 通知句柄失败（错误码 {}）", code))?;

        let context = Box::into_raw(Box::new(NotificationContext { tx }));
        // SAFETY: 句柄有效，context 存活至 Drop 注销回调之后才释放。
        let code = unsafe {
            (api.register_notification)(
                client.handle,
                L2_NOTIFICATION_SOURCE_WLAN_ACM,
                0,
                Some(wlan_notification_callback),
                context.cast::<c_void>(),
                ptr::null(),
                ptr::null_mut(),
            )
        };

        if code != ERROR_SUCCESS {
            // SAFETY: 注册失败，系统不会再调用回调，可立即回收 context。
            unsafe {
                drop(Box::from_raw(context));
            }
            return Err(format!("注册 WLAN 变更通知失败（错误码 {}）", code));
        }

        // 将所有权从临时 RAII 转移到订阅结构体，避免 Drop 提前关闭。
        let handle = client.handle;
        client.handle = ptr::null_mut();

        Ok(Self {
            api,
            handle,
            context,
        })
    }

    /// 显式在阻塞线程中注销通知并关闭句柄，避免阻塞异步运行时。
    pub async fn close(self) {
        let _ = tokio::task::spawn_blocking(move || {
            drop(self);
        })
        .await;
    }
}

fn cleanup_subscription(
    api: &'static WlanApi,
    handle: *mut c_void,
    context: *mut NotificationContext,
) {
    // SAFETY: 先传 NONE 注销（Win32 保证阻塞到在途回调返回），再关闭句柄，最后释放 context。
    unsafe {
        if !handle.is_null() {
            let _ = (api.register_notification)(
                handle,
                WLAN_NOTIFICATION_SOURCE_NONE,
                0,
                None,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            );
            let _ = (api.close_handle)(handle, ptr::null());
        }
        if !context.is_null() {
            drop(Box::from_raw(context));
        }
    }
}

impl Drop for WlanNotificationSubscription {
    fn drop(&mut self) {
        if !self.handle.is_null() || !self.context.is_null() {
            let handle = self.handle;
            let context = self.context;
            self.handle = ptr::null_mut();
            self.context = ptr::null_mut();
            cleanup_subscription(self.api, handle, context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn win32_wlan_struct_layouts_match_windows_sdk() {
        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(size_of::<Dot11Ssid>(), 36);
        assert_eq!(offset_of!(Dot11Ssid, u_ssid_length), 0);
        assert_eq!(offset_of!(Dot11Ssid, uc_ssid), 4);

        assert_eq!(size_of::<WlanInterfaceInfo>(), 532);
        assert_eq!(offset_of!(WlanInterfaceInfo, interface_guid), 0);
        assert_eq!(offset_of!(WlanInterfaceInfo, str_interface_description), 16);
        assert_eq!(offset_of!(WlanInterfaceInfo, is_state), 528);
        assert_eq!(offset_of!(WlanInterfaceInfoList, interface_info), 8);

        assert_eq!(size_of::<WlanProfileInfo>(), 516);
        assert_eq!(offset_of!(WlanProfileInfo, str_profile_name), 0);
        assert_eq!(offset_of!(WlanProfileInfo, dw_flags), 512);
        assert_eq!(offset_of!(WlanProfileInfoList, profile_info), 8);

        assert_eq!(size_of::<WlanAssociationAttributes>(), 68);
        assert_eq!(offset_of!(WlanAssociationAttributes, dot11_ssid), 0);
        assert_eq!(offset_of!(WlanAssociationAttributes, dot11_bss_type), 36);
        assert_eq!(offset_of!(WlanAssociationAttributes, dot11_bssid), 40);
        assert_eq!(offset_of!(WlanAssociationAttributes, dot11_phy_type), 48);

        assert_eq!(size_of::<WlanSecurityAttributes>(), 16);
        assert_eq!(size_of::<WlanConnectionAttributes>(), 604);
        assert_eq!(offset_of!(WlanConnectionAttributes, is_state), 0);
        assert_eq!(
            offset_of!(WlanConnectionAttributes, wlan_connection_mode),
            4
        );
        assert_eq!(offset_of!(WlanConnectionAttributes, str_profile_name), 8);
        assert_eq!(
            offset_of!(WlanConnectionAttributes, wlan_association_attributes),
            520
        );
        assert_eq!(
            offset_of!(WlanConnectionAttributes, wlan_security_attributes),
            588
        );
    }
}
