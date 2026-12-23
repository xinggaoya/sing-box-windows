#!/bin/sh
# 仅在真正卸载/清除时移除服务文件；升级时保留，由应用启动后的服务更新逻辑负责刷新
arg="$1"
case "$arg" in
  remove|purge|0)
    rm -f /etc/systemd/system/cn.moncn.singbox.tun-helper.service
    rm -rf /usr/local/lib/cn.moncn.singbox-tun-helper
    rm -f /run/cn.moncn.singbox.tun-helper.sock /run/cn.moncn.singbox.tun-helper.kernel.pid
    rm -f /run/cn.moncn.singbox.tun-config-*.json
    systemctl daemon-reload >/dev/null 2>&1 || true
    ;;
esac
exit 0
