//! 活跃内核选择（桌面与移动端共用）。
//!
//! 持久化字段是 `AppConfig.active_kernel`；这里额外维护一个进程内缓存，
//! 供进程名探测、TUN 辅助服务等同步调用点读取，避免为了一个内核标识反复读库。

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use kernel_contract::KernelKind;

static ACTIVE_KERNEL: AtomicU8 = AtomicU8::new(0);
static INITIALIZED: AtomicBool = AtomicBool::new(false);

pub fn set_cached_kind(kind: KernelKind) {
    ACTIVE_KERNEL.store(kind.index() as u8, Ordering::SeqCst);
    INITIALIZED.store(true, Ordering::SeqCst);
}

pub fn cached_kind() -> KernelKind {
    KernelKind::from_index(ACTIVE_KERNEL.load(Ordering::SeqCst) as usize)
}

/// 进程内缓存是否已由存储加载 / 内核切换流程赋值。
pub fn is_initialized() -> bool {
    INITIALIZED.load(Ordering::SeqCst)
}

pub fn normalize_active_kernel(raw: &str) -> KernelKind {
    KernelKind::parse(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_is_lossless() {
        let previous = cached_kind();
        set_cached_kind(KernelKind::Mihomo);
        assert_eq!(cached_kind(), KernelKind::Mihomo);
        set_cached_kind(KernelKind::SingBox);
        assert_eq!(cached_kind(), KernelKind::SingBox);
        set_cached_kind(previous);
    }
}
