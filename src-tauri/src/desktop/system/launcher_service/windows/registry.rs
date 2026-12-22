//! 启动器服务的 HKLM 注册表读写（使用已有的 `winreg` crate）。
//!
//! 布局：
//! ```text
//! HKLM\SOFTWARE\cn.moncn.singbox\LauncherService
//!   InstalledVersion  REG_SZ
//!   \Users\<SID>
//!     ExePath          REG_SZ
//!     PreferencesPath  REG_SZ
//! ```

use super::super::model::{
    REG_BASE_KEY, REG_SUBKEY_USERS, REG_VALUE_EXE_PATH, REG_VALUE_INSTALLED_EXE_SHA256,
    REG_VALUE_INSTALLED_VERSION, REG_VALUE_PREFERENCES_PATH,
};
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::RegKey;

#[derive(Debug, Clone)]
pub struct UserRegistryEntry {
    pub exe_path: String,
    pub preferences_path: String,
}

fn users_key_path() -> String {
    format!(r"{}\{}", REG_BASE_KEY, REG_SUBKEY_USERS)
}

fn user_key_path(sid: &str) -> String {
    format!(r"{}\{}", users_key_path(), sid)
}

/// 读取服务拷贝版本号（普通用户可读）。
pub fn read_installed_version() -> Option<String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey_with_flags(REG_BASE_KEY, KEY_READ).ok()?;
    key.get_value(REG_VALUE_INSTALLED_VERSION).ok()
}

/// 写入服务拷贝版本号（需管理员或 LocalSystem）。
pub fn write_installed_version(version: &str) -> Result<(), String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let (key, _) = hklm
        .create_subkey_with_flags(REG_BASE_KEY, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("打开注册表键失败: {}", e))?;
    key.set_value(REG_VALUE_INSTALLED_VERSION, &version)
        .map_err(|e| format!("写入 InstalledVersion 失败: {}", e))
}

/// 读取服务拷贝 exe 的 SHA-256（普通用户可读）。
pub fn read_installed_exe_sha256() -> Option<String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey_with_flags(REG_BASE_KEY, KEY_READ).ok()?;
    key.get_value(REG_VALUE_INSTALLED_EXE_SHA256).ok()
}

/// 写入服务拷贝 exe 的 SHA-256（需管理员或 LocalSystem）。
pub fn write_installed_exe_sha256(hash: &str) -> Result<(), String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let (key, _) = hklm
        .create_subkey_with_flags(REG_BASE_KEY, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("打开注册表键失败: {}", e))?;
    key.set_value(REG_VALUE_INSTALLED_EXE_SHA256, &hash)
        .map_err(|e| format!("写入 InstalledExeSha256 失败: {}", e))
}

/// 读取指定用户的注册记录（普通用户可读）。
pub fn read_user_entry(sid: &str) -> Option<UserRegistryEntry> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm
        .open_subkey_with_flags(user_key_path(sid), KEY_READ)
        .ok()?;
    let exe_path: String = key.get_value(REG_VALUE_EXE_PATH).ok()?;
    let preferences_path: String = key.get_value(REG_VALUE_PREFERENCES_PATH).ok()?;
    Some(UserRegistryEntry {
        exe_path,
        preferences_path,
    })
}

/// 写入指定用户的注册记录（需管理员或 LocalSystem）。
pub fn write_user_entry(sid: &str, exe_path: &str, preferences_path: &str) -> Result<(), String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let (key, _) = hklm
        .create_subkey_with_flags(user_key_path(sid), KEY_READ | KEY_WRITE)
        .map_err(|e| format!("创建用户注册表键失败: {}", e))?;
    key.set_value(REG_VALUE_EXE_PATH, &exe_path)
        .map_err(|e| format!("写入 ExePath 失败: {}", e))?;
    key.set_value(REG_VALUE_PREFERENCES_PATH, &preferences_path)
        .map_err(|e| format!("写入 PreferencesPath 失败: {}", e))?;
    Ok(())
}

/// 枚举所有已注册用户的 `(SID, UserRegistryEntry)`。
pub fn list_user_entries() -> Vec<(String, UserRegistryEntry)> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(users_key) = hklm.open_subkey_with_flags(users_key_path(), KEY_READ) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for sid in users_key.enum_keys().flatten() {
        if let Some(entry) = read_user_entry(&sid) {
            entries.push((sid, entry));
        }
    }
    entries
}

/// 删除指定用户的注册子键（不存在时视为成功）。
pub fn delete_user_entry(sid: &str) -> Result<(), String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    match hklm.delete_subkey_all(user_key_path(sid)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("删除用户注册表键失败: {}", err)),
    }
}

/// 是否仍有已注册用户子键。
pub fn has_any_user_entries() -> bool {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(users_key) = hklm.open_subkey_with_flags(users_key_path(), KEY_READ) else {
        return false;
    };
    users_key.enum_keys().next().is_some()
}

/// 删除整个 `LauncherService` 注册表键（不存在时视为成功）。
pub fn delete_base_key() -> Result<(), String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    match hklm.delete_subkey_all(REG_BASE_KEY) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("删除注册表基键失败: {}", err)),
    }
}
