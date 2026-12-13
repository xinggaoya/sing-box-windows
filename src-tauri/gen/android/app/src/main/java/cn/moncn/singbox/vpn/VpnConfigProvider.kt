package cn.moncn.singbox.vpn

/**
 * 「内核请求重载配置」的标记位。
 *
 * Tauri 的安卓插件只有 Rust → Kotlin 单向调用，没有反向消息通道，
 * 所以内核发起重载请求时只能**记标记**，由 Rust 侧轮询消费
 * （见 `VpnPlugin.consumeReloadRequest`）。
 *
 * 语义说明：内核的 `serviceReload()` 回调运行在 Go 线程上且**要求同步返回**，
 * 因此这里立即返回当前缓存配置（内核用旧配置继续跑），
 * Rust 侧随后用新配置再重载一次——效果等价，且不会阻塞内核线程。
 */
object VpnConfigProvider {
    @Volatile
    private var reloadRequested = false

    /** 标记一次重载请求 */
    fun markReloadRequested() {
        reloadRequested = true
    }

    /** 读取并清除标记 */
    fun consumeReloadRequested(): Boolean {
        val requested = reloadRequested
        reloadRequested = false
        return requested
    }
}
