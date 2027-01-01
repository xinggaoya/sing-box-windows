use super::{embedded_version_file_name, is_embedded_newer};
use kernel_contract::KernelKind;

#[test]
fn 双内核使用独立的内嵌版本文件() {
    assert_eq!(
        embedded_version_file_name(KernelKind::SingBox),
        "version.txt"
    );
    assert_eq!(
        embedded_version_file_name(KernelKind::Mihomo),
        "mihomo-version.txt"
    );
}

#[test]
fn 内嵌版本比较支持双内核的语义化版本() {
    assert_eq!(is_embedded_newer("1.14.4", "1.14.13"), Some(true));
    assert_eq!(is_embedded_newer("1.19.36", "1.19.36"), Some(false));
    assert_eq!(is_embedded_newer("v1.19.36", "1.19.35"), Some(false));
    assert_eq!(is_embedded_newer("1.19.36", "v1.20.0"), Some(true));
}

#[test]
fn 无法解析的版本采取保守策略() {
    assert_eq!(is_embedded_newer("", "1.19.36"), None);
    assert_eq!(is_embedded_newer("dev-build", "1.19.36"), None);
    assert_eq!(is_embedded_newer("dev-build", "dev-build"), Some(false));
}
