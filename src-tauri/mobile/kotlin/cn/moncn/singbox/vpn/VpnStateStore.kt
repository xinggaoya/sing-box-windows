package cn.moncn.singbox.vpn

/**
 * VPN 运行状态。
 *
 * 用普通 Kotlin 而非 Compose state：本工程是 Tauri 应用（WebView 前端），
 * 状态通过 Tauri 插件回传给 Rust，再由 Rust 推给前端。
 */
enum class VpnState {
    IDLE,
    CONNECTING,
    CONNECTED,
    ERROR;

    companion object {
        fun fromRaw(raw: String?): VpnState = when (raw?.uppercase()) {
            "CONNECTING" -> CONNECTING
            "CONNECTED" -> CONNECTED
            "ERROR" -> ERROR
            else -> IDLE
        }
    }
}

/**
 * VPN 状态存储（线程安全）。
 *
 * 原实现用 Compose 的 `mutableStateOf`，迁移到 Tauri 后不再需要 Compose 依赖，
 * 改为 `@Volatile` + 同步更新，避免引入 UI 框架。
 */
object VpnStateStore {
    @Volatile
    var state: VpnState = VpnState.IDLE
        private set

    @Volatile
    var lastError: String? = null
        private set

    fun update(newState: VpnState, error: String? = null) {
        state = newState
        lastError = error
    }
}
