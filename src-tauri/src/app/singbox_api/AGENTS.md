# singbox_api —— gRPC 协议层（`type: "api"`，gRPC-Web 帧）

> 上游：sing-box 官方 `daemon/started_service.proto`（目标内核 **1.14.4**）。

## 职责

| 文件 | 角色 |
| ---- | ---- |
| `client.rs` | gRPC-Web 传输（HTTP/1.1 + 帧编解码）+ **方法名**；只暴露上游真实存在的方法 |
| `proto.rs` | 手写 protobuf 解码（varint / length-delimited / 嵌套 message） |
| `types.rs` | 跨语言类型（`#[derive(TS)]` → `src/types/generated/`） |
| `mod.rs` | 模块出口与公共类型再导出 |

业务语义**不在这一层**：查询代理组、选择节点、自定义规则、路由规则等由
`app/core/proxy_service/` 负责翻译成前端可用的语义。

## ⚠️ 硬约束：方法名必须在上游 proto 里存在

**调用上游不存在的方法不会报错，只会被静默吞成「空结果」**——
上游对未知方法返回 `Grpc-Status: 12`（`Unimplemented`）的 trailers-only 响应，
而 trailers-only 形态把状态码放在 **HTTP 响应头**里，body 是空的。
只读 body trailer 的客户端会把 `grpc_status` 留在 0（= 成功），
于是「方法不存在」被当成「调用成功但没有数据」。

这个坑已经真实踩过：`GetRules` / `GetServices` / unary `NetworkQualityTest`
**在上游根本不存在**，项目却照着旧 Clash API 的语义调用了它们，
导致规则页永远显示「暂无规则」、测速永远显示全 0。

### 核对方法

```bash
gh api "repos/SagerNet/sing-box/contents/daemon/started_service.proto?ref=v1.14.4" \
  --jq '.content' | base64 -d | grep -oE "rpc [A-Za-z]+"
```

**新增任何方法调用前，先在这个清单里确认方法名存在。**
清单里没有 → 不能调（要么改用真实存在的流式方法，要么换成读活动配置文件）。

### 当前使用的方法（21 个，全部已核对存在于上游 v1.14.4）

`GetVersion` / `GetStartedAt` / `GetClashModeStatus` / `GetDeprecatedWarnings` /
`SetClashMode` / `SelectOutbound` / `SetGroupExpand` / `URLTest` /
`CloseConnection` / `CloseAllConnections` /
`SubscribeStatus` / `SubscribeGroups` / `SubscribeLog` / `SubscribeConnections` /
`SubscribeOutbounds` / `SubscribeServiceStatus` / `SubscribeClashMode` /
`SubscribeTailscaleStatus` / `SubscribeUSBIPServerStatus` /
`SubscribeOpenConnectStatus` / `SubscribeOpenVPNStatus` /
`StartNetworkQualityTest`

### 服务状态没有 unary 方法

上游**没有** `GetServices`。服务状态（Tailscale / USB-IP / OpenConnect / OpenVPN）
只能从上面四条 `Subscribe*Status` 流里读，由
`app/core/kernel_service/event.rs::run_services_relay` 聚合成一份列表，
再以 `services-data` 事件推给前端。前端**不要**再找「查询服务列表」的命令。

## 状态解析：body trailer 优先于 HTTP 响应头

`client.rs::parse_response_headers` 同时读两处状态：

1. HTTP 响应头里的 `grpc-status` / `grpc-message`（trailers-only 错误的唯一载体）
2. body trailer 帧里的 `grpc-status` / `grpc-message`（更精确，**优先**）

任何非 0 状态都必须以 `Err` 冒泡到前端，**不允许**退化成空列表。

## 约定

- 传输层错误用 `ApiError`（`Http` / `Decode` / `Closed`），错误文案用**英文**
  （这一层是技术诊断层；业务层的用户文案由前端语言包组装）。
- 新增/修改跨语言结构体必须走 `#[derive(TS)]` + `export_to`，
  **不要手写前端 interface**；`src/types/generated/grpc-types.test.ts` 守护漂移。
- 后端**不要**在展示字段里拼带语言的句子（如「3 个设备」）：
  要计数就传结构化字段（如 `device_count`），文案由前端 `t()` 组装。
