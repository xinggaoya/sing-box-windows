//! 极简 protobuf 解码器（仅支持我们需要的子集）
//!
//! 实现 protobuf wire format：
//! - wire type 0 = varint（int32/int64/uint32/uint64/bool/enum）
//! - wire type 1 = 64-bit（fixed64/sfixed64/double）—— 不使用
//! - wire type 2 = length-delimited（string/bytes/embedded message）
//! - wire type 5 = 32-bit（fixed32/sfixed32/float）—— 不使用
//!
//! 参考：<https://protobuf.dev/programming-guides/encoding/>

use super::types::{
    ClashModeStatus, Connection, ConnectionEvent, ConnectionEventType, ConnectionEvents, Group,
    GroupItem, Groups, Log, LogEntry, LogLevel, OutboundList, ServiceStatus, ServiceStatusSnapshot,
    Status,
};
// 1.14 新增类型（ServiceList / NetworkQualityFrame）在 decoder 内 use，避免循环依赖

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("buffer underflow at offset {0}")]
    Underflow(usize),
    #[error("invalid varint at offset {0}")]
    InvalidVarint(usize),
    #[error("invalid utf-8 at offset {0}")]
    InvalidUtf8(usize),
    #[error("invalid enum value {0} at field {1}")]
    InvalidEnum(i32, u32),
    #[error("unknown wire type {0} at field {1}")]
    UnknownWire(u8, u32),
    #[error("length mismatch: tag at offset {0} expects {1} bytes but only {2} available")]
    LengthMismatch(usize, usize, usize),
}

/// Protobuf 解码器游标
pub struct Decoder<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub fn eof(&self) -> bool {
        self.pos >= self.buf.len()
    }

    /// 读取 1 字节
    pub fn read_u8(&mut self) -> Result<u8, DecodeError> {
        if self.pos >= self.buf.len() {
            return Err(DecodeError::Underflow(self.pos));
        }
        let b = self.buf[self.pos];
        self.pos += 1;
        Ok(b)
    }

    /// 读取 varint（LEB128）
    pub fn read_varint(&mut self) -> Result<u64, DecodeError> {
        let mut result: u64 = 0;
        let mut shift = 0u32;
        let start = self.pos;
        loop {
            if self.pos >= self.buf.len() {
                return Err(DecodeError::InvalidVarint(start));
            }
            let b = self.buf[self.pos];
            self.pos += 1;
            result |= ((b & 0x7f) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
            if shift >= 64 {
                return Err(DecodeError::InvalidVarint(start));
            }
        }
    }

    /// 读取 wire-type-2 的 length-delimited 字段体，返回 body 切片引用
    pub fn read_bytes(&mut self) -> Result<&'a [u8], DecodeError> {
        let len = self.read_varint()? as usize;
        let start = self.pos;
        if self.pos + len > self.buf.len() {
            return Err(DecodeError::LengthMismatch(start, len, self.remaining()));
        }
        let body = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        Ok(body)
    }

    /// 读取 string（wire-type-2 + UTF-8）
    pub fn read_string(&mut self) -> Result<String, DecodeError> {
        let body = self.read_bytes()?;
        let start = self.pos - body.len();
        String::from_utf8(body.to_vec()).map_err(|_| DecodeError::InvalidUtf8(start))
    }

    /// 读取 bool（wire-type-0）
    pub fn read_bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.read_varint()? != 0)
    }

    /// 读取 i32（wire-type-0，解码为 varint 后转 i32）
    pub fn read_i32(&mut self) -> Result<i32, DecodeError> {
        Ok(self.read_varint()? as i32)
    }

    /// 读取 i64（wire-type-0）
    pub fn read_i64(&mut self) -> Result<i64, DecodeError> {
        Ok(self.read_varint()? as i64)
    }

    /// 跳过当前字段（按 wire type 处理）。
    /// protobuf 要求解码器必须能跳过任意 wire type 的未知字段,否则上游新增一个
    /// fixed64/fixed32 字段就会让整条流解码失败（relay 只 warn 并丢帧,表现为静默停更）。
    pub fn skip_field(&mut self, wire_type: u8) -> Result<(), DecodeError> {
        match wire_type {
            0 => {
                self.read_varint()?;
            }
            1 => {
                // fixed64
                if self.pos + 8 > self.buf.len() {
                    return Err(DecodeError::Underflow(self.pos));
                }
                self.pos += 8;
            }
            2 => {
                let _ = self.read_bytes()?;
            }
            5 => {
                // fixed32
                if self.pos + 4 > self.buf.len() {
                    return Err(DecodeError::Underflow(self.pos));
                }
                self.pos += 4;
            }
            _ => return Err(DecodeError::UnknownWire(wire_type, 0)),
        }
        Ok(())
    }
}

// ============ Message 解码函数 ============

pub fn decode_groups(buf: &[u8]) -> Result<Groups, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut groups = Groups::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => {
                let body = dec.read_bytes()?;
                groups.group.push(decode_group(body)?);
            }
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(groups)
}

fn decode_group(buf: &[u8]) -> Result<Group, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut group = Group::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => group.tag = dec.read_string()?,
            (2, 2) => group.group_type = dec.read_string()?,
            (3, 0) => group.selectable = dec.read_bool()?,
            (4, 2) => group.selected = dec.read_string()?,
            (5, 0) => group.is_expand = dec.read_bool()?,
            (6, 2) => {
                let body = dec.read_bytes()?;
                group.items.push(decode_group_item(body)?);
            }
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(group)
}

fn decode_group_item(buf: &[u8]) -> Result<GroupItem, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut item = GroupItem::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => item.tag = dec.read_string()?,
            (2, 2) => item.item_type = dec.read_string()?,
            (3, 0) => item.url_test_time = dec.read_i64()?,
            (4, 0) => item.url_test_delay = dec.read_i32()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(item)
}

pub fn decode_outbound_list(buf: &[u8]) -> Result<OutboundList, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut out = OutboundList::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => {
                let body = dec.read_bytes()?;
                out.outbounds.push(decode_group_item(body)?);
            }
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(out)
}

pub fn decode_status(buf: &[u8]) -> Result<Status, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut s = Status::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 0) => s.memory = dec.read_varint()?,
            (2, 0) => s.goroutines = dec.read_i32()?,
            (3, 0) => s.connections_in = dec.read_i32()?,
            (4, 0) => s.connections_out = dec.read_i32()?,
            (5, 0) => s.traffic_available = dec.read_bool()?,
            (6, 0) => s.uplink = dec.read_i64()?,
            (7, 0) => s.downlink = dec.read_i64()?,
            (8, 0) => s.uplink_total = dec.read_i64()?,
            (9, 0) => s.downlink_total = dec.read_i64()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(s)
}

pub fn decode_log(buf: &[u8]) -> Result<Log, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut log = Log::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => {
                let body = dec.read_bytes()?;
                log.messages.push(decode_log_message(body)?);
            }
            (2, 0) => log.reset = dec.read_bool()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(log)
}

fn decode_log_message(buf: &[u8]) -> Result<LogEntry, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut entry = LogEntry::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 0) => {
                let v = dec.read_i32()?;
                entry.level = LogLevel::from(v);
            }
            (2, 2) => entry.message = dec.read_string()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(entry)
}

pub fn decode_connection_events(buf: &[u8]) -> Result<ConnectionEvents, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut events = ConnectionEvents::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => {
                let body = dec.read_bytes()?;
                events.events.push(decode_connection_event(body)?);
            }
            (2, 0) => events.reset = dec.read_bool()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(events)
}

fn decode_connection_event(buf: &[u8]) -> Result<ConnectionEvent, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut event = ConnectionEvent::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 0) => event.event_type = ConnectionEventType::from(dec.read_i32()?),
            (2, 2) => event.id = dec.read_string()?,
            (3, 2) => {
                let body = dec.read_bytes()?;
                event.connection = Some(decode_connection(body)?);
            }
            (4, 0) => event.uplink_delta = dec.read_i64()?,
            (5, 0) => event.downlink_delta = dec.read_i64()?,
            (6, 0) => event.closed_at = dec.read_i64()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(event)
}

fn decode_connection(buf: &[u8]) -> Result<Connection, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut c = Connection::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => c.id = dec.read_string()?,
            (2, 2) => c.inbound = dec.read_string()?,
            (3, 2) => c.inbound_type = dec.read_string()?,
            (4, 0) => c.ip_version = dec.read_i32()?,
            (5, 2) => c.network = dec.read_string()?,
            (6, 2) => c.source = dec.read_string()?,
            (7, 2) => c.destination = dec.read_string()?,
            (8, 2) => c.domain = dec.read_string()?,
            (9, 2) => c.protocol = dec.read_string()?,
            (10, 2) => c.user = dec.read_string()?,
            (11, 2) => c.from_outbound = dec.read_string()?,
            (12, 0) => c.created_at = dec.read_i64()?,
            (13, 0) => c.closed_at = dec.read_i64()?,
            (14, 0) => c.uplink = dec.read_i64()?,
            (15, 0) => c.downlink = dec.read_i64()?,
            (16, 0) => c.uplink_total = dec.read_i64()?,
            (17, 0) => c.downlink_total = dec.read_i64()?,
            (18, 2) => c.rule = dec.read_string()?,
            (19, 2) => c.outbound = dec.read_string()?,
            (20, 2) => c.outbound_type = dec.read_string()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(c)
}

pub fn decode_service_status(buf: &[u8]) -> Result<ServiceStatusSnapshot, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut snap = ServiceStatusSnapshot::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 0) => {
                let v = dec.read_i32()?;
                snap.status = ServiceStatus::from(v);
            }
            (2, 2) => snap.error_message = dec.read_string()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(snap)
}

pub fn decode_clash_mode_status(buf: &[u8]) -> Result<ClashModeStatus, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut s = ClashModeStatus::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 2) => {
                let body = dec.read_bytes()?;
                let s_str = std::str::from_utf8(body)
                    .map_err(|_| DecodeError::InvalidUtf8(dec.pos() - body.len()))?;
                s.mode_list.push(s_str.to_string());
            }
            (2, 2) => s.current_mode = dec.read_string()?,
            _ => dec.skip_field(wire)?,
        }
    }
    Ok(s)
}

// ============ sing-box 1.14 新增 decoder ============

/// 1.14 服务端点状态解码（Tailscale / OpenConnect / OpenVPN 共用）
///
/// 上游**没有** `GetServices` unary 方法，服务状态只能从四条 server-streaming 里读：
/// - `SubscribeTailscaleStatus`   → `TailscaleStatusUpdate{ endpoints = 1 }`
/// - `SubscribeOpenConnectStatus`  → `OpenConnectStatusUpdate{ endpoints = 1 }`
/// - `SubscribeOpenVPNStatus`      → `OpenVPNStatusUpdate{ endpoints = 1 }`
///
/// 三者的端点消息**字段布局一致**，因此共用一个解码器：
/// `endpointTag (1, string) / state (2, string) / stateText (3, string)`
/// （Tailscale 的第 2 个字段叫 `backendState`，语义相同。）
pub fn decode_service_endpoints(
    buf: &[u8],
    service_type: &str,
) -> Result<Vec<super::types::Service>, DecodeError> {
    use super::types::Service;
    let mut dec = Decoder::new(buf);
    let mut services = Vec::new();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        if (field, wire) == (1, 2) {
            let body = dec.read_bytes()?;
            let mut sdec = Decoder::new(body);
            let mut name = String::new();
            let mut state = String::new();
            let mut state_text = String::new();
            while !sdec.eof() {
                let stag = sdec.read_varint()?;
                let sfield = (stag >> 3) as u32;
                let swire = (stag & 0x07) as u8;
                match (sfield, swire) {
                    (1, 2) => name = sdec.read_string()?,
                    (2, 2) => state = sdec.read_string()?,
                    (3, 2) => state_text = sdec.read_string()?,
                    _ => sdec.skip_field(swire)?,
                }
            }
            services.push(Service {
                name,
                r#type: service_type.to_string(),
                running: service_state_is_running(service_type, &state),
                detail: if state_text.is_empty() {
                    state
                } else {
                    state_text
                },
                device_count: None,
            });
        } else {
            dec.skip_field(wire)?;
        }
    }
    Ok(services)
}

/// USBIP 服务器状态解码（`SubscribeUSBIPServerStatus`）
///
/// `USBIPServerStatusUpdate{ servers = 1 }` →
/// `USBIPServerStatus{ serverTag (1, string) / devices (2, repeated USBSharedDevice) }`
pub fn decode_usbip_servers(buf: &[u8]) -> Result<Vec<super::types::Service>, DecodeError> {
    use super::types::Service;
    let mut dec = Decoder::new(buf);
    let mut services = Vec::new();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        if (field, wire) == (1, 2) {
            let body = dec.read_bytes()?;
            let mut sdec = Decoder::new(body);
            let mut server_tag = String::new();
            let mut device_count = 0usize;
            while !sdec.eof() {
                let stag = sdec.read_varint()?;
                let sfield = (stag >> 3) as u32;
                let swire = (stag & 0x07) as u8;
                match (sfield, swire) {
                    (1, 2) => server_tag = sdec.read_string()?,
                    (2, 2) => {
                        // devices 是嵌套 message，只统计个数（前端不需要设备明细）
                        let _ = sdec.read_bytes()?;
                        device_count += 1;
                    }
                    _ => sdec.skip_field(swire)?,
                }
            }
            services.push(Service {
                name: server_tag,
                r#type: "usbip".to_string(),
                running: true,
                // 设备数走结构化字段：后端不拼带语言的句子，文案由前端语言包组装。
                detail: String::new(),
                device_count: Some(device_count as u32),
            });
        } else {
            dec.skip_field(wire)?;
        }
    }
    Ok(services)
}

/// 不同服务的「可用」判定口径不同：
/// - Tailscale：`backendState == "Running"`
/// - OpenConnect / OpenVPN：`state == "Connected"`
fn service_state_is_running(service_type: &str, state: &str) -> bool {
    match service_type {
        "tailscale" => state.eq_ignore_ascii_case("running"),
        "openconnect" | "openvpn" => state.eq_ignore_ascii_case("connected"),
        _ => !state.is_empty(),
    }
}

/// 1.14 `StartNetworkQualityTest` 的一帧进度解码
///
/// 上游 `NetworkQualityTestProgress` 字段号：
///   phase (1, int32) / downloadCapacity (2, int64) / uploadCapacity (3, int64) /
///   downloadRPM (4, int32) / uploadRPM (5, int32) / idleLatencyMs (6, int32) /
///   elapsedMs (7, int64) / isFinal (8, bool) / error (9, string)
pub fn decode_network_quality_frame(
    buf: &[u8],
) -> Result<super::types::NetworkQualityFrame, DecodeError> {
    let mut dec = Decoder::new(buf);
    let mut frame = super::types::NetworkQualityFrame::default();
    let mut phase = 0i32;
    let mut idle_latency_ms = 0i32;
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match (field, wire) {
            (1, 0) => phase = dec.read_i32()?,
            (2, 0) => frame.result.download_speed_bps = dec.read_i64()?,
            (3, 0) => frame.result.upload_speed_bps = dec.read_i64()?,
            (4, 0) => {
                // downloadRPM：下行往返时延
                frame.result.download_latency_ms = dec.read_i32()?;
            }
            (5, 0) => {
                // uploadRPM：上行往返时延
                frame.result.upload_latency_ms = dec.read_i32()?;
            }
            (6, 0) => idle_latency_ms = dec.read_i32()?,
            (7, 0) => {
                // elapsedMs：总耗时，前端不用，但保留在帧里便于排障
                let _ = dec.read_i64()?;
            }
            (8, 0) => frame.is_final = dec.read_bool()?,
            (9, 2) => frame.error = dec.read_string()?,
            _ => dec.skip_field(wire)?,
        }
    }
    // 空闲时延同时充当 TCP RTT（上游没有单独的 RTT 字段）
    if frame.result.tcp_rtt_ms == 0 {
        frame.result.tcp_rtt_ms = idle_latency_ms;
    }
    let _ = phase;
    Ok(frame)
}

/// 1.14 GetDeprecatedWarnings 解码
/// proto 字段号：
///   DeprecatedWarnings.warnings (1) -> repeated DeprecatedWarning
///   DeprecatedWarning.message (1) / impending (2, bool) / migrationLink (3) /
///   description (4) / deprecatedVersion (5) / scheduledVersion (6)
pub fn decode_deprecated_warnings(
    buf: &[u8],
) -> Result<super::types::DeprecatedWarnings, DecodeError> {
    use super::types::DeprecatedWarning;
    let mut dec = Decoder::new(buf);
    let mut list = super::types::DeprecatedWarnings::default();
    while !dec.eof() {
        let tag = dec.read_varint()?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        if (field, wire) == (1, 2) {
            let body = dec.read_bytes()?;
            let mut wdec = Decoder::new(body);
            let mut warning = DeprecatedWarning::default();
            while !wdec.eof() {
                let wtag = wdec.read_varint()?;
                let wfield = (wtag >> 3) as u32;
                let wwire = (wtag & 0x07) as u8;
                match (wfield, wwire) {
                    (1, 2) => warning.message = wdec.read_string()?,
                    (2, 0) => warning.impending = wdec.read_bool()?,
                    (3, 2) => warning.migration_link = wdec.read_string()?,
                    (4, 2) => warning.description = wdec.read_string()?,
                    (5, 2) => warning.deprecated_version = wdec.read_string()?,
                    (6, 2) => warning.scheduled_version = wdec.read_string()?,
                    _ => wdec.skip_field(wwire)?,
                }
            }
            list.warnings.push(warning);
        } else {
            dec.skip_field(wire)?;
        }
    }
    Ok(list)
}

// ============ 请求侧编码辅助 ============
//
// 注意:请求 body 的编码在 client.rs 内自带一份正确实现（encode_field_tag(field, wire)
// 双参数版 + encode_string）。本模块曾有一套单参数 encode_field_tag(硬编码 wire-type-2)
// 和长度前缀写错(恒为 0)的 encode_string,是历史上 grpc-status 13 "invalid wire-format
// data" 的根因,已删除以免误用;这里只保留 varint 编码供测试与潜在调用方使用。

pub fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

/// 把 `DecodeError` 转换为可跨线程的 `String`
pub fn decode_error_to_string(e: &DecodeError) -> String {
    format!("{}", e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_roundtrip() {
        for v in [0u64, 1, 127, 128, 255, 16384, u32::MAX as u64, u64::MAX] {
            let mut buf = Vec::new();
            encode_varint(v, &mut buf);
            let mut dec = Decoder::new(&buf);
            assert_eq!(dec.read_varint().unwrap(), v);
        }
    }

    #[test]
    fn decode_empty_groups() {
        let groups = decode_groups(&[]).unwrap();
        assert!(groups.group.is_empty());
    }

    #[test]
    fn skip_unknown_fixed_width_fields() {
        // field 15 wire-type 1 (fixed64) + 8 字节体,后跟 field 1 wire-type 0 varint 42
        let mut buf = vec![
            (15 << 3) | 1,
            0x11,
            0x22,
            0x33,
            0x44,
            0x55,
            0x66,
            0x77,
            0x88,
        ];
        buf.push(1 << 3); // field 1, wire type 0
        buf.push(42);
        let mut dec = Decoder::new(&buf);
        let tag = dec.read_varint().unwrap();
        assert_eq!((tag >> 3, tag & 0x07), (15, 1));
        dec.skip_field(1).unwrap();
        let tag2 = dec.read_varint().unwrap();
        assert_eq!((tag2 >> 3, tag2 & 0x07), (1, 0));
        assert_eq!(dec.read_varint().unwrap(), 42);
    }

    #[test]
    fn skip_unknown_fixed32_fields() {
        // field 15 wire-type 5 (fixed32) + 4 字节体,后跟 field 1 wire-type 0 varint 7
        let mut buf = vec![(15 << 3) | 5, 0xde, 0xad, 0xbe, 0xef];
        buf.push(1 << 3);
        buf.push(7);
        let mut dec = Decoder::new(&buf);
        let tag = dec.read_varint().unwrap();
        assert_eq!((tag >> 3, tag & 0x07), (15, 5));
        dec.skip_field(5).unwrap();
        let tag2 = dec.read_varint().unwrap();
        assert_eq!((tag2 >> 3, tag2 & 0x07), (1, 0));
        assert_eq!(dec.read_varint().unwrap(), 7);
    }
}
