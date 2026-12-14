package cn.moncn.singbox.vpn

object VpnDefaults {
    const val SESSION_NAME = "SingBox"

    /**
     * TUN 网卡地址。
     *
     * sing-box 1.14 起，内核按「`address` 列表中的第一个 IPv4 地址 + 1」派生
     * 下发给系统的 DNS 服务器地址（未显式配置 `dns_address` 时）。
     * 因此本地址必须是 `/30` 子网内的**可用主机地址**：
     *
     * - `10.0.0.2/30` → 派生地址 `10.0.0.3` 恰为该 /30 的**广播地址**，
     *   Linux 内核会直接丢弃发往广播地址的报文，系统 DNS 与 TCP 全部不可用；
     * - `172.18.0.1/30` → 派生地址 `172.18.0.2`，是合法主机地址。
     *
     * 取值与官方文档示例一致（172.18.0.1/30）。
     */
    const val ADDRESS = "172.18.0.1"
    const val PREFIX = 30

    /** 下发给系统的 DNS 服务器地址（与 TUN 同子网的可用主机位） */
    const val DNS = "172.18.0.2"

    /**
     * TUN 的 TCP/IP 栈（平台事实，仅作记录）。
     *
     * 必须使用 `gvisor`（sing-tun 自带的用户态协议栈）：
     * `system` / `mixed` 的 TCP 依赖内核 socketpair 转发，实测在 Android 上
     * TCP 连接全部超时（UDP/QUIC 正常），表现为「浏览器还能上、微信等
     * TCP 应用完全没网」。
     *
     * 真正生效的覆盖点在共享核心 `PlatformProfile::forced_tun_stack()`：
     * 生成 / 补丁 / 历史配置归一化三条路径都会写死 gvisor。
     * 这里保留常量用于说明平台事实，不要靠修改配置里的 `tun_stack` 来切换。
     */
    const val STACK = "gvisor"

    const val MTU = 1500
}
