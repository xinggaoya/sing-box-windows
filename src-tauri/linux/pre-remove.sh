#!/bin/sh
# 卸载/升级前停止并禁用 TUN 辅助服务（系统卸载器兜底）
systemctl stop cn.moncn.singbox.tun-helper.service >/dev/null 2>&1 || true
systemctl disable cn.moncn.singbox.tun-helper.service >/dev/null 2>&1 || true
exit 0
