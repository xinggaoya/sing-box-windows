use super::common::{
    build_dns_server_config, kernel_log_output_path, DNS_CN, DNS_MDNS, DNS_PROXY, DNS_RESOLVER,
    RS_GEOIP_CN, RS_GEOSITE_ADS, RS_GEOSITE_CN, RS_GEOSITE_GEOLOCATION_NOT_CN, RS_GEOSITE_GOOGLE,
    RS_GEOSITE_NETFLIX, RS_GEOSITE_OPENAI, RS_GEOSITE_PRIVATE, RS_GEOSITE_TELEGRAM,
    RS_GEOSITE_YOUTUBE,
};
use super::config_intent::ConfigIntent;
use super::config_render::{
    build_fakeip_dns_server, build_http_clients, build_inbounds, sync_fake_dns_route_rules,
    sync_fake_dns_rules, HTTP_CLIENT_DIRECT_DOWNLOAD_TAG,
};
use super::config_rules::{build_dns_rules, build_route_rules, dns_final_server};
use super::config_schema::{
    CacheFileConfig, DnsConfig, DnsServerConfig, ExperimentalConfig, LogConfig,
    RemoteRuleSetConfig, RouteConfig, SingBoxConfig,
};
use super::paths::GenPaths;
use crate::model::state_model::AppConfig;
use serde_json::{json, Value};
// 兼容旧引用：这些 tag 之前是 `config_generator` 的 `pub const`，保留同名导出以降低未来重构的破坏性。
pub use super::common::{
    TAG_AUTO, TAG_BLOCK, TAG_DIRECT, TAG_GOOGLE, TAG_MANUAL, TAG_NETFLIX, TAG_OPENAI, TAG_TELEGRAM,
    TAG_YOUTUBE,
};

/// 生成一份“通用且更适合国内环境”的 sing-box 配置骨架（不依赖模板文件）。
///
/// 目标：
/// - 默认规则：国内域名/IP 直连，其他走代理（可“绕过国内域名”）。
/// - DNS：国内用国内 DNS，非国内用 DoH（尽量避免污染）。
/// - 启用 sing-box 1.14+ 官方 `type: api` 服务，供前端通过 gRPC-Web 交互（节点选择、测速、连接管理等）。
///
/// `paths` 注入与运行环境相关的路径（内核工作目录 / rule-set 本地缓存目录）；
/// 缺失的路径对应字段不会被写入（见 [`GenPaths`]）。
pub fn generate_base_config(app_config: &AppConfig, paths: &GenPaths) -> Value {
    let intent = ConfigIntent::from_app_config(app_config);
    render_skeleton(&intent, paths)
}

/// 按平台 profile 生成配置。
///
/// 桌面端用 [`generate_base_config`]（等价于桌面 profile，输出逐字节相同）；
/// 移动端用本函数传入自己的 [`PlatformProfile`]——进程内内核不写
/// `services: [{ type: "api" }]`，其余语义与桌面完全一致。
pub fn generate_base_config_with_profile(
    app_config: &AppConfig,
    paths: &GenPaths,
    profile: &crate::platform::PlatformProfile,
) -> Value {
    let intent = ConfigIntent::from_app_config(app_config).with_platform(profile);
    render_skeleton(&intent, paths)
}

/// 从配置意图渲染一份完整的 sing-box 配置骨架。
///
/// 生成路径与补丁路径共用同一份配置语义（见 [`ConfigIntent`]），
/// 因此这里**不再回调** `settings_patch::apply_app_settings_to_config`：
/// 那条链路的"清理旧字段 / 补 api 服务"逻辑对本就全新的配置没有意义，
/// 而让"生成"依赖"补丁"正是双模型的根源。
///
/// 入口（inbounds）由 [`config_render::build_inbounds`] 产出，与补丁路径共用同一实现。
fn render_skeleton(intent: &ConfigIntent, paths: &GenPaths) -> Value {
    let dns_strategy = intent.dns_strategy;

    let default_outbound = intent.default_outbound;

    let mut outbounds: Vec<Value> = vec![
        json!({
            "type": "urltest",
            "tag": TAG_AUTO,
            "outbounds": [TAG_DIRECT],
            "url": intent.urltest_url,
            // ⚠️ 不要开 `interrupt_exist_connections`：urltest 每次测速都可能改选节点，
            // 一旦开启，**所有**走这个分组的长连接（视频 / 远程桌面 / 下载）会被成批掐断，
            // 表现为「后台跑久了网络就断」。sing-box 官方默认就是 false。
            // 连接堆积由内核自身的超时回收处理，不需要靠杀掉连接来清理。
            "interrupt_exist_connections": false,
            // 测速连接的空闲超时（sing-box 默认 30m）；调小只是让测速连接更早释放，
            // 与用户长连接无关。
            "idle_timeout": "10m",
            "interval": "3m",
            "tolerance": 50
        }),
        json!({
            "type": "selector",
            "tag": TAG_MANUAL,
            // 手动切换分组暴露“自动选择 + 订阅节点”，并把 direct 放在**最后**：
            // direct 只是“代理全挂时的逃生通道”（全部直连），
            // 放最后可确保默认选择仍是“自动选择”，不会误选成直连。
            "outbounds": [TAG_AUTO, TAG_DIRECT]
        }),
    ];

    // 应用分流组：默认开启（对大多数用户比较实用），可在设置页关闭。
    if intent.enable_app_groups {
        outbounds.extend([
            json!({
                "type": "selector",
                "tag": TAG_TELEGRAM,
                "outbounds": [TAG_MANUAL, TAG_AUTO]
            }),
            json!({
                "type": "selector",
                "tag": TAG_YOUTUBE,
                "outbounds": [TAG_MANUAL, TAG_AUTO]
            }),
            json!({
                "type": "selector",
                "tag": TAG_NETFLIX,
                "outbounds": [TAG_MANUAL, TAG_AUTO]
            }),
            json!({
                "type": "selector",
                "tag": TAG_OPENAI,
                "outbounds": [TAG_MANUAL, TAG_AUTO]
            }),
            json!({
                "type": "selector",
                "tag": TAG_GOOGLE,
                "outbounds": [TAG_MANUAL, TAG_AUTO]
            }),
        ]);
    }

    outbounds.extend([
        json!({ "type": "direct", "tag": TAG_DIRECT }),
        json!({ "type": "block", "tag": TAG_BLOCK }),
    ]);

    // DNS / 路由规则的定义集中在 `config_rules` 模块：生成路径与补丁路径共用同一份语义，
    // 避免两条路径写歪（详见该模块的文档注释）。
    let mut dns_rules: Vec<Value> = build_dns_rules(intent);

    sync_fake_dns_rules(&mut dns_rules, intent);

    // 远程 rule-set 与本地缓存副本（1.14 initial_path）共用同一份清单，
    // 见 `remote_rule_set_sources`。缓存目录未初始化时不写 initial_path。
    //
    // 下载出站（1.14 原生写法）：所有 rule-set 经 `http_clients["default"]` 下载，
    // detour 跟随用户的下载出站偏好；仅当偏好为 manual 时，private 这类本机规则集
    // 单独走 `http_clients["direct-download"]`（直连），保持 1.13 时代 `download_detour` 的语义。
    let download_via_manual = intent.download_via_manual();
    let rule_set_cache_dir = paths.rule_set_cache_dir.as_deref();
    let rule_sets = remote_rule_set_sources(intent)
        .iter()
        .map(|source| {
            let initial_path = rule_set_cache_dir.map(|dir| {
                dir.join(format!("{}.srs", source.tag))
                    .to_string_lossy()
                    .to_string()
            });
            let http_client = (download_via_manual && source.direct_detour)
                .then(|| HTTP_CLIENT_DIRECT_DOWNLOAD_TAG.to_string());
            remote_rule_set_value(source, initial_path, http_client)
        })
        .collect::<Vec<Value>>();

    let mut route_rules: Vec<Value> = build_route_rules(intent);

    // fakeip 生成的地址段需要显式直连，确保连接能够回到内核并完成域名逆向映射。
    // 与补丁路径共用 `config_render::sync_fake_dns_route_rules`，保证两条路径的规则形态一致。
    sync_fake_dns_route_rules(
        &mut route_rules,
        intent,
        &[(
            intent.fake_dns.ipv4_range.clone(),
            intent.fake_dns.ipv6_range.clone(),
        )],
    );

    // 注意：这里的 outbounds 只是骨架，订阅节点注入后会补齐 TAG_AUTO/TAG_MANUAL
    // 以及各业务分流组的候选列表。
    //
    // 这里用结构体序列化生成 JSON，减少“字符串 key + json! 拼装”的维护成本：
    // - 字段改名/移动时更容易被编译器发现
    // - 减少复制粘贴造成的漏字段/错字段
    let base = SingBoxConfig {
        log: LogConfig {
            disabled: false,
            level: "info".to_string(),
            timestamp: true,
            // 将内核日志写入工作目录文件，避免 GUI 拉起时 console/stderr 输出长期堆积。
            // 工作目录不可用时不写 `output`（保持与旧实现“路径缺失就不写”的语义一致）。
            output: paths.kernel_work_dir.as_deref().map(kernel_log_output_path),
        },
        experimental: ExperimentalConfig {
            cache_file: CacheFileConfig {
                enabled: true,
                // 1.14 替代 `store_rdrc`：Fake DNS 依赖反向域名映射缓存，开启持久化可降低切换网络后的映射丢失。
                store_dns: intent.fake_dns_enabled().then_some(true),
            },
        },
        dns: DnsConfig {
            servers: build_dns_servers(intent, default_outbound),
            rules: dns_rules,
            // 1.14 乐观 DNS 缓存：重复查询命中过期缓存立即返回 + 后台刷新，降低尾延迟。
            // ⚠️ 必须显式写出**陈旧窗口上限**：`optimistic: true` 的隐含默认值是 **3 天**，
            // 一旦缓存里的结果被污染或 CDN 换了 IP，客户端会被钉死在坏地址上长达 3 天，
            // 表现为「后台跑久了网络就坏，只能重启内核」（重启只是清空了内存缓存）。
            optimistic: intent.dns_optimistic.then(|| {
                if intent.dns_optimistic_timeout.trim().is_empty() {
                    json!({ "enabled": true })
                } else {
                    json!({
                        "enabled": true,
                        "timeout": intent.dns_optimistic_timeout.trim()
                    })
                }
            }),
            // per-query / per-server DNS 超时（1.14 新增）；为空时不写入
            timeout: (!intent.dns_timeout.is_empty()).then(|| intent.dns_timeout.clone()),
            reverse_mapping: intent.fake_dns_enabled().then_some(true),
            // 兜底解析器：默认国内解析器（不依赖代理），见 `ConfigIntent::dns_final`
            final_server: dns_final_server(intent).to_string(),
        },
        inbounds: build_inbounds(intent, None),
        outbounds,
        route: RouteConfig {
            rule_set: rule_sets,
            rules: route_rules,
            final_outbound: default_outbound.to_string(),
            auto_detect_interface: true,
            default_domain_resolver: Some(json!({
                "server": DNS_RESOLVER,
                "strategy": dns_strategy
            })),
            // 1.14 新增：指定默认 HTTP 客户端供所有远程 rule-set 下载使用
            default_http_client: Some("default".to_string()),
        },
        // 1.14 顶层 HTTP 客户端（替代 rule_set.download_detour）：
        // "default" 供所有 rule-set 下载使用，detour 跟随下载出站偏好；
        // 偏好为 manual 时额外提供 "direct-download"，供 private 等本机规则集固定直连。
        // ⚠️ 直连客户端**不能写 detour**：detour 指向空 direct 出站会让内核启动失败，
        // 详见 `config_render::build_http_clients` 的说明。
        http_clients: Some(build_http_clients(intent)),
        // services 由下方二次注入（要追加 services 字段）
        services: None,
    };

    let mut config = serde_json::to_value(base).expect("SingBoxConfig 序列化失败");

    // 注入 sing-box 1.14+ 官方 gRPC API 服务（替代实验性的 Clash API）。
    // 端口从 AppConfig.api_port 读取，与历史 Clash API 默认端口一致（28955）。
    // 监听地址固定本机，避免对外暴露控制端口。
    // dashboard.enabled 由 AppConfig.enable_web_dashboard 控制（默认 false，继续用本项目 Vue UI）。
    if let Some(root) = config.as_object_mut() {
        // 移动端（进程内 libbox）不写 api service：它自带 CommandServer，
        // 多开一个 gRPC-Web 端口既没用又扩大攻击面。
        if intent.write_api_service {
            let mut api_service = json!({
                "type": "api",
                "listen": "127.0.0.1",
                "listen_port": intent.api_port,
                "dashboard": { "enabled": intent.web_dashboard }
            });
            if intent.web_dashboard {
                // 启用 dashboard 时同时提供 secret（用 listen_port 派生一个本地 secret）
                // 防止 dashboard 在公网意外暴露时无鉴权
                api_service["secret"] = json!(format!("{:x}", intent.api_port));
            }
            root.insert("services".to_string(), json!([api_service]));
        }

        // 1.14 新增：可选的 Tailscale endpoint（实验性，需要 Tailscale auth key）
        if let Some(tailscale) = intent.tailscale.as_ref() {
            let mut tailscale_endpoint = json!({
                "type": "tailscale",
                "tag": "tailscale-endpoint"
            });
            // Tailscale SSH server（1.14 新增）— 需 tailnet ACL 配合
            if tailscale.run_ssh_server {
                tailscale_endpoint["ssh_server"] = json!({ "enabled": true });
            }
            // Taildrop 收件箱目录（1.14 新增）
            if !tailscale.taildrop_directory.is_empty() {
                tailscale_endpoint["taildrop_directory"] = json!(tailscale.taildrop_directory);
            }
            root.insert("endpoints".to_string(), json!([tailscale_endpoint]));
        }
    }

    config
}

fn build_dns_servers(intent: &ConfigIntent, default_outbound: &str) -> Vec<DnsServerConfig> {
    // DNS server 自身域名的解析用独立的 bootstrap 策略，不跟随全局 prefer_ipv6，
    // 避免无 IPv6 路由时 dns.alidns.com 的 AAAA 优先导致 DNS 拨号整体失败。
    let bootstrap_strategy = intent.dns_bootstrap_strategy;
    let mut servers = vec![
        build_dns_server_with_fallback(
            DNS_PROXY,
            &intent.dns_proxy,
            Some(bootstrap_strategy),
            Some(default_outbound),
            Some(DNS_RESOLVER),
            "https://1.1.1.1/dns-query",
        ),
        build_dns_server_with_fallback(
            DNS_CN,
            &intent.dns_cn,
            Some(bootstrap_strategy),
            Some(TAG_DIRECT),
            Some(DNS_RESOLVER),
            "h3://dns.alidns.com/dns-query",
        ),
        build_dns_server_with_fallback(
            DNS_RESOLVER,
            &intent.dns_resolver,
            Some(bootstrap_strategy),
            Some(TAG_DIRECT),
            None,
            "114.114.114.114",
        ),
    ];

    // 1.14 mDNS server（*.local / link-local 反向解析）；由 build_dns_rules 里的
    // mDNS 域名后缀规则引用
    if intent.dns_use_mdns {
        servers.push(build_mdns_dns_server());
    }

    // 假 DNS server 放在最后：补丁路径的 `sync_fake_dns_server` 采用
    // "先移除旧的、再追加到末尾"的写法，两条路径的 server 顺序必须一致。
    if intent.fake_dns_enabled() {
        servers.push(build_fakeip_dns_server(intent));
    }

    servers
}

/// 构造 1.14 新增的 mDNS DNS server。mdns server 不需要 server/server_port 等参数,
/// 自动监听 mDNS 多播组（224.0.0.251:5353 / [ff02::fb]:5353）解析 *.local 名称。
fn build_mdns_dns_server() -> DnsServerConfig {
    DnsServerConfig {
        tag: DNS_MDNS.to_string(),
        server_type: Some("mdns".to_string()),
        server: None,
        server_port: None,
        path: None,
        interface: None,
        inet4_range: None,
        inet6_range: None,
        domain_resolver: None,
        detour: None,
    }
}

fn build_dns_server_with_fallback(
    tag: &str,
    raw_address: &str,
    strategy: Option<&str>,
    detour: Option<&str>,
    resolver_tag: Option<&str>,
    fallback_address: &str,
) -> DnsServerConfig {
    build_dns_server_config(tag, raw_address, strategy, detour, resolver_tag).unwrap_or_else(|_| {
        build_dns_server_config(tag, fallback_address, strategy, detour, resolver_tag)
            .expect("内置 DNS fallback 地址必须可解析")
    })
}

fn remote_rule_set_value(
    source: &RemoteRuleSetSource,
    initial_path: Option<String>,
    http_client: Option<String>,
) -> Value {
    let rs = RemoteRuleSetConfig {
        tag: source.tag.to_string(),
        kind: "remote".to_string(),
        format: "binary".to_string(),
        url: source.url.to_string(),
        // 1.14 新增：本地初始副本路径（rule_set_cache_service 预热），缓存未初始化时不写入
        initial_path,
        // 1.14 原生写法：经顶层 `http_clients` 下载（1.13 的 deprecated `download_detour` 不再写入）
        http_client,
        update_interval: source.update_interval.to_string(),
    };
    serde_json::to_value(rs).expect("RemoteRuleSetConfig 序列化失败")
}

/// 远程 rule-set 来源清单条目：配置生成与 rule-set 缓存预热共用同一份定义，
/// 避免 tag / URL / 更新间隔在两处维护导致漂移。
pub struct RemoteRuleSetSource {
    pub tag: &'static str,
    pub url: &'static str,
    pub update_interval: &'static str,
    /// true 时固定走 direct 下载（如本机专用规则集），false 跟随用户的下载出站设置
    pub direct_detour: bool,
}

/// 当前配置将生成的全部远程 rule-set（顺序与 route.rule_set 一致）。
/// `rule_set_cache_service::warm_rule_set_cache` 也用这份清单预热本地副本。
pub fn remote_rule_set_sources(intent: &ConfigIntent) -> Vec<RemoteRuleSetSource> {
    let mut sources = Vec::new();
    if intent.block_ads {
        sources.push(RemoteRuleSetSource {
            tag: RS_GEOSITE_ADS,
            url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-category-ads-all.srs",
            update_interval: "1d",
            direct_detour: false,
        });
    }
    sources.extend([
        RemoteRuleSetSource {
            tag: RS_GEOSITE_CN,
            url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-cn.srs",
            update_interval: "1d",
            direct_detour: false,
        },
        RemoteRuleSetSource {
            tag: RS_GEOSITE_GEOLOCATION_NOT_CN,
            url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-geolocation-!cn.srs",
            update_interval: "1d",
            direct_detour: false,
        },
    ]);
    if intent.enable_app_groups {
        sources.extend([
            RemoteRuleSetSource {
                tag: RS_GEOSITE_TELEGRAM,
                url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-telegram.srs",
                update_interval: "7d",
                direct_detour: false,
            },
            RemoteRuleSetSource {
                tag: RS_GEOSITE_YOUTUBE,
                url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-youtube.srs",
                update_interval: "7d",
                direct_detour: false,
            },
            RemoteRuleSetSource {
                tag: RS_GEOSITE_NETFLIX,
                url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-netflix.srs",
                update_interval: "7d",
                direct_detour: false,
            },
            RemoteRuleSetSource {
                tag: RS_GEOSITE_OPENAI,
                url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-openai.srs",
                update_interval: "7d",
                direct_detour: false,
            },
            RemoteRuleSetSource {
                tag: RS_GEOSITE_GOOGLE,
                url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-google.srs",
                update_interval: "7d",
                direct_detour: false,
            },
        ]);
    }
    sources.extend([
        RemoteRuleSetSource {
            tag: RS_GEOSITE_PRIVATE,
            url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geosite/rule-set/geosite-private.srs",
            update_interval: "7d",
            direct_detour: true,
        },
        RemoteRuleSetSource {
            tag: RS_GEOIP_CN,
            url: "https://gh-proxy.com/https://raw.githubusercontent.com/SagerNet/sing-geoip/rule-set/geoip-cn.srs",
            update_interval: "1d",
            direct_detour: false,
        },
    ]);
    sources
}

/// 基于骨架配置注入节点，并更新“自动选择/手动切换”等组的候选列表。
pub fn generate_config_with_nodes(
    app_config: &AppConfig,
    nodes: &[Value],
    paths: &GenPaths,
    profile: &crate::platform::PlatformProfile,
) -> Result<Value, String> {
    // 配置语义只翻译一次：生成骨架与注入节点共用同一份 intent
    //
    // 平台 profile 必须带上：移动端不能写 `services: [api]`——
    // 安卓上 127.0.0.1 是跨应用共享的 loopback，无鉴权的 gRPC 控制端口
    // 等于把内核的切出站 / 断连接 / 改模式能力开放给设备上任意应用。
    let intent = ConfigIntent::from_app_config(app_config).with_platform(profile);
    let mut config = render_skeleton(&intent, paths);
    inject_nodes(&mut config, &intent, nodes)?;
    Ok(config)
}

pub fn inject_nodes(
    config: &mut Value,
    intent: &ConfigIntent,
    nodes: &[Value],
) -> Result<(), String> {
    let outbounds = ensure_outbounds_array(config)?;

    // 预先收集已有 tag，避免节点 tag 与内置出站/分组冲突。
    let mut existing_tags = std::collections::HashSet::<String>::new();
    for ob in outbounds.iter() {
        if let Some(tag) = ob.get("tag").and_then(|t| t.as_str()) {
            existing_tags.insert(tag.to_string());
        }
    }

    let mut normalized_nodes = Vec::<Value>::with_capacity(nodes.len());
    // 用于注入到“自动选择/手动切换”等分组的节点列表。
    // 注意：订阅里可能会夹带“提示节点/占位节点”（如 server=0.0.0.0），放进 urltest 会导致启动时默认选中无效节点，表现为全部无法联网。
    let mut group_node_tags = Vec::<String>::with_capacity(nodes.len());

    let resolver_strategy = intent.node_resolver_strategy;

    for (idx, node) in nodes.iter().cloned().enumerate() {
        let mut node_obj = node
            .as_object()
            .cloned()
            .ok_or_else(|| format!("节点不是对象: index={}", idx))?;

        let raw_tag = node_obj
            .get("tag")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if raw_tag.is_empty() {
            return Err(format!("节点缺少 tag: index={}", idx));
        }
        if node_obj
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .is_empty()
        {
            return Err(format!("节点缺少 type: tag={}, index={}", raw_tag, idx));
        }

        // 若 tag 冲突，则自动改名，避免覆盖内置分组/出站。
        let mut tag = raw_tag.clone();
        if existing_tags.contains(&tag) {
            // 先用 index 尝试一次，避免同名节点时生成可读且相对稳定的 tag。
            let candidate = format!("节点-{}-{}", raw_tag, idx);
            if !existing_tags.contains(&candidate) {
                tag = candidate;
            } else {
                // 极端情况下仍可能冲突（例如订阅自带同名 + 已存在相同格式 tag），这里兜底确保唯一性。
                let mut counter = 1usize;
                loop {
                    let candidate = format!("节点-{}-{}", raw_tag, counter);
                    if !existing_tags.contains(&candidate) {
                        tag = candidate;
                        break;
                    }
                    counter = counter.saturating_add(1);
                }
            }
        }
        existing_tags.insert(tag.clone());
        node_obj.insert("tag".to_string(), Value::String(tag.clone()));

        // 为“节点 server 是域名”的出站补上 domain_resolver，避免出现 DNS 循环依赖：
        // - DNS_PROXY 的 DoH/DoH3 可以走代理出站（防污染/可解析被墙域名）
        // - 代理节点本身的域名用 dns_resolver（直连）解析
        // 这样即便 DNS_PROXY 需要走代理，也不会反过来依赖 DNS_PROXY 来解析节点域名。
        if let Some(server) = node_obj.get("server").and_then(|v| v.as_str()) {
            let server = server.trim();
            if !server.is_empty()
                && server != "0.0.0.0"
                && server.parse::<std::net::IpAddr>().is_err()
                && !node_obj.contains_key("domain_resolver")
            {
                node_obj.insert(
                    "domain_resolver".to_string(),
                    json!({
                        "server": DNS_RESOLVER,
                        "strategy": resolver_strategy
                    }),
                );
            }
        }

        // 只把“看起来可用”的节点加入分组候选，避免 urltest 初始选择到无效节点（如 server=0.0.0.0）。
        if should_include_node_in_groups(&node_obj) {
            group_node_tags.push(tag.clone());
        }
        normalized_nodes.push(Value::Object(node_obj));
    }

    // 1) 更新 TAG_AUTO(urltest) 只包含节点（避免把 direct 当作最快导致全直连）。
    // 2) 更新 TAG_MANUAL(selector) 包含自动选择 + 每个节点（不包含 direct，避免 UI 误选直连）。
    // 3) 业务分流组补齐节点列表，避免只剩“自动/手动”无法直选节点。
    ensure_urltest_and_selector(outbounds, &group_node_tags)?;
    ensure_app_group_selectors(outbounds, &group_node_tags)?;

    // 追加节点出站
    for node in normalized_nodes {
        outbounds.push(node);
    }

    Ok(())
}

fn should_include_node_in_groups(node_obj: &serde_json::Map<String, Value>) -> bool {
    // 订阅里经常会夹带提示节点：server=0.0.0.0 或空字符串。
    // 这些节点在 Clash 内核里通常不会被默认选中，但放进 sing-box 的 urltest 初始候选会导致“启动即断网”。
    let server = node_obj
        .get("server")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    if server.is_empty() {
        return false;
    }
    // 明确屏蔽不可路由地址
    if server == "0.0.0.0" {
        return false;
    }

    true
}

fn ensure_outbounds_array(config: &mut Value) -> Result<&mut Vec<Value>, String> {
    let root = config
        .as_object_mut()
        .ok_or_else(|| "配置根不是 JSON 对象".to_string())?;
    if !root.contains_key("outbounds") {
        root.insert("outbounds".to_string(), json!([]));
    }
    root.get_mut("outbounds")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| "outbounds 不是数组".to_string())
}

fn ensure_urltest_and_selector(
    outbounds: &mut Vec<Value>,
    node_tags: &[String],
) -> Result<(), String> {
    let auto_idx = ensure_outbound_index(outbounds, TAG_AUTO, || {
        json!({
            "type": "urltest",
            "tag": TAG_AUTO,
            "outbounds": [],
            // ⚠️ 保持 false：urltest 改选节点时会把走这个分组的长连接成批掐断，
            // 表现为「后台跑久了网络就断」。官方默认同样是 false。
            "interrupt_exist_connections": false,
            "idle_timeout": "10m",
            "url": "http://cp.cloudflare.com/generate_204",
            "interval": "3m",
            "tolerance": 50
        })
    })?;

    let manual_idx = ensure_outbound_index(outbounds, TAG_MANUAL, || {
        json!({
            "type": "selector",
            "tag": TAG_MANUAL,
            "outbounds": []
        })
    })?;

    // 自动选择候选列表
    let auto_list = if node_tags.is_empty() {
        vec![Value::String(TAG_DIRECT.to_string())]
    } else {
        node_tags.iter().cloned().map(Value::String).collect()
    };
    {
        let auto = outbounds
            .get_mut(auto_idx)
            .and_then(|v| v.as_object_mut())
            .ok_or_else(|| format!("outbound(tag={}) 不是对象", TAG_AUTO))?;
        auto.insert("outbounds".to_string(), Value::Array(auto_list));
        // 补丁路径可能残留旧值（true），这里强制对齐
        auto.insert("interrupt_exist_connections".to_string(), json!(false));
    }

    // 手动切换候选列表：自动选择 + 每个节点 + 直连（放最后，仅作为逃生通道）
    let mut manual_list = Vec::<Value>::with_capacity(2 + node_tags.len());
    manual_list.push(Value::String(TAG_AUTO.to_string()));
    for tag in node_tags {
        manual_list.push(Value::String(tag.clone()));
    }
    manual_list.push(Value::String(TAG_DIRECT.to_string()));
    {
        let manual = outbounds
            .get_mut(manual_idx)
            .and_then(|v| v.as_object_mut())
            .ok_or_else(|| format!("outbound(tag={}) 不是对象", TAG_MANUAL))?;
        manual.insert("outbounds".to_string(), Value::Array(manual_list));
    }

    Ok(())
}

fn ensure_app_group_selectors(outbounds: &mut [Value], node_tags: &[String]) -> Result<(), String> {
    let group_tags = [
        TAG_TELEGRAM,
        TAG_YOUTUBE,
        TAG_NETFLIX,
        TAG_OPENAI,
        TAG_GOOGLE,
    ];

    for group_tag in group_tags {
        let Some(idx) = outbounds
            .iter()
            .position(|o| o.get("tag").and_then(|t| t.as_str()) == Some(group_tag))
        else {
            continue;
        };

        let mut group_list = Vec::<Value>::with_capacity(2 + node_tags.len());
        group_list.push(Value::String(TAG_MANUAL.to_string()));
        group_list.push(Value::String(TAG_AUTO.to_string()));
        for tag in node_tags {
            group_list.push(Value::String(tag.clone()));
        }

        let group = outbounds
            .get_mut(idx)
            .and_then(|v| v.as_object_mut())
            .ok_or_else(|| format!("outbound(tag={}) 不是对象", group_tag))?;
        group.insert("outbounds".to_string(), Value::Array(group_list));
    }

    Ok(())
}

fn ensure_outbound_index<F>(
    outbounds: &mut Vec<Value>,
    tag: &str,
    create: F,
) -> Result<usize, String>
where
    F: FnOnce() -> Value,
{
    if let Some((idx, _)) = outbounds
        .iter()
        .enumerate()
        .find(|(_, o)| o.get("tag").and_then(|t| t.as_str()) == Some(tag))
    {
        return Ok(idx);
    }

    outbounds.push(create());
    Ok(outbounds.len().saturating_sub(1))
}

/// 把用户自定义规则注入到已生成的 sing-box 配置的 `route.rules` 中。
///
/// 设计说明：
/// - 插入位置：在第一条“私网/CN 直连”默认规则**之前**，保证用户自定义规则优先于内置分流。
///   具体策略是插到 `route.rules` 数组头部 sniff/resolve/hijack/global/direct-mode 之后，
///   即“第一条带 rule_set 或 ip_cidr 的默认直连规则”之前；为保持实现简单稳定，
///   这里统一插到数组末尾、但放在内置私网直连段之前——通过在生成阶段预留标记实现。
///
/// 实际实现采用更稳妥的方式：直接把规则插到 `route.rules` 末尾（在 `final` 之前）。
/// sing-box 规则匹配是顺序匹配，自定义规则放在默认规则之后仍能命中“未被前面规则覆盖”的流量，
/// 例如自定义“openai.com → direct”会优先生效，因为默认规则里 openai 走代理组（非直连），
/// 而用户的 direct 规则只会在域名同时命中时由顺序决定——为确保用户意图优先，
/// 我们把自定义规则插入到默认私网/CN 直连段之前（即 `sniff/resolve/hijack/clash_mode` 之后）。
///
/// 参数：
/// - `config`: 完整 sing-box 配置（会被原地修改）
/// - `rules`: 用户自定义规则（已过滤 enabled=true）
/// - `default_outbound`: action=Proxy 时使用的出站 tag
///
/// 返回注入的规则数量（0 表示无注入，调用方可据此决定是否触发重载）。
pub fn inject_custom_rules(
    config: &mut Value,
    rules: &[crate::model::custom_rule::CustomRule],
    default_outbound: &str,
) -> usize {
    let route_rules = match config
        .get_mut("route")
        .and_then(|r| r.get_mut("rules"))
        .and_then(|rules| rules.as_array_mut())
    {
        Some(arr) => arr,
        None => return 0,
    };

    let custom_values: Vec<Value> = rules
        .iter()
        .filter_map(|r| r.to_route_rule(default_outbound))
        .collect();
    if custom_values.is_empty() {
        return 0;
    }

    let injected = custom_values.len();

    // 找到“第一条默认直连/分流规则”的索引（特征：含 rule_set 或 ip_cidr 或 domain），
    // 把自定义规则插到它之前，使自定义规则优先于内置 CN/GeoIP/私网分流。
    let insert_pos = route_rules
        .iter()
        .position(|rule| {
            rule.get("rule_set").is_some()
                || rule.get("ip_cidr").is_some()
                || rule.get("domain").is_some()
                || rule.get("domain_suffix").is_some()
        })
        .unwrap_or(route_rules.len());

    for (offset, value) in custom_values.into_iter().enumerate() {
        route_rules.insert(insert_pos + offset, value);
    }

    injected
}

#[cfg(test)]
#[path = "config_generator.tests.rs"]
mod tests;

#[cfg(test)]
#[path = "config_golden.tests.rs"]
// 模块名与文件名对齐：cargo test 的过滤是**子串匹配**，
// 之前的 `golden_tests` 让 `cargo test config_golden` 一个测试都匹配不到
// （命令会以“0 passed”假性通过），改名后该命令能真正跑到黄金样本断言。
mod config_golden;
