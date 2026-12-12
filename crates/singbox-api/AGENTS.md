# singbox-api —— gRPC 协议层（`type: "api"`）+ 可替换传输层

> 上游：sing-box 官方 `daemon/started_service.proto`（目标内核 **1.14.4**）。

## 职责

| 文件 | 角色 |
| ---- | ---- |
| `client.rs` | **协议层**：客户端句柄（`ApiClientHandle`）+ **方法名** + gRPC 线格式帧（`read_frame` / `parse_grpc_frames`）+ 订阅循环；只暴露上游真实存在的方法 |
| `proto.rs` | 手写 protobuf 解码（varint / length-delimited / 嵌套 message） |
| `types.rs` | 跨语言类型（`#[derive(TS)]` → `src/types/generated/`） |
| `transport/mod.rs` | **传输层抽象**：`GrpcTransport` / `GrpcStream` trait |
| `transport/tests.rs` | 传输抽象的守护测试（内存假传输驱动 `with_transport`） |
| `transport/grpc_web.rs` | gRPC-Web over HTTP/1.1 传输（桌面端实现） |
| `lib.rs` | 模块出口与公共类型再导出 |

业务语义**不在这一层**：查询代理组、选择节点、自定义规则、路由规则等由
`src-tauri/src/shared/proxy_service/` 负责翻译成前端可用的语义。

## 传输层抽象（移动端接入点）

上游 `daemon.StartedService` 是**同一个服务**，桌面端与移动端只是接入方式不同：

| | 接入方式 | 实现 |
| --- | --- | --- |
| 桌面端 | `127.0.0.1:<api_port>`，HTTP/1.1 + gRPC-Web | `transport/grpc_web.rs` |
| 移动端 | 进程内 libbox，Unix socket `command.sock` + 原生 gRPC/HTTP2 | 子项目②「安卓打通」实现 |

因此传输被抽成两个 trait（`transport/mod.rs`）：

- `GrpcTransport`：`unary()` / `open_stream()`——只管“把 protobuf 发出去、把载荷收回来”
- `GrpcStream`：逐条吐载荷的服务端流

**编解码、方法名、订阅循环、响应类型在两层之上完全共用**：
`ApiClientHandle` 持有 `Arc<dyn GrpcTransport>`。
桌面端用 `new()`（等价于用 `GrpcWebTransport`，**仅在 `grpc-web` feature 开启时存在**）；
移动端用 `with_transport(config, Arc<dyn GrpcTransport>)` 注入自己的传输。
`transport` 模块**不解析业务语义**——解码仍在 `proto.rs`，避免两端出现两份编解码实现。

新增传输实现时：只需实现 `GrpcTransport`（以及流类型的 `GrpcStream`），
**不要**在传输层里加 `if mobile { ... }` 之类的条件编译。

## ⚠️ 硬约束：本 crate 不得引入 `tauri` / `sqlx`

它是纯协议层，桌面端与移动端共用。`reqwest` 只允许出现在 `transport/` 下
（传输层是唯一允许依赖 HTTP 客户端的地方）。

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
`src-tauri/src/desktop/kernel_service/event.rs::run_services_relay` 聚合成一份列表，
再以 `services-data` 事件推给前端。前端**不要**再找「查询服务列表」的命令。

## 状态解析：body trailer 优先于 HTTP 响应头

`transport/grpc_web.rs::parse_response_headers` 同时读两处状态（gRPC-Web 传输用；
原生 gRPC 传输的 trailer 由 h2 帧自带，不走这段代码）：

1. HTTP 响应头里的 `grpc-status` / `grpc-message`（trailers-only 错误的唯一载体）
2. body trailer 帧里的 `grpc-status` / `grpc-message`（更精确，**优先**）

任何非 0 状态都必须以 `Err` 冒泡到前端，**不允许**退化成空列表。

## 约定

- 传输层错误用 `ApiError`（`Transport` / `Http` / `Grpc` / `Decode` / `Closed`），错误文案用**英文**
  （这一层是技术诊断层；业务层的用户文案由前端语言包组装）。
  `Transport` 预留给非 HTTP 传输（移动端）；桌面端 gRPC-Web 传输的建连/IO 故障仍走
  `Http`，**错误文案不要改**（与搬迁前一致）。
- 新增/修改跨语言结构体必须走 `#[derive(TS)]` + `export_to`，
  **不要手写前端 interface**；`src/types/generated/grpc-types.test.ts` 守护漂移。
  **本 crate 的 `export_to` 路径基准是 `<包根>/bindings/`**，因此指向仓库的
  `src/types/generated/` 必须写 `../../../src/types/generated/...`（三级 `..`）。
- 后端**不要**在展示字段里拼带语言的句子（如「3 个设备」）：
  要计数就传结构化字段（如 `device_count`），文案由前端 `t()` 组装。
