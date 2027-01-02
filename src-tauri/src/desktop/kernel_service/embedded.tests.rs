use super::is_embedded_newer;
use kernel_contract::KernelKind;

#[test]
fn 双内核使用独立的内嵌版本文件() {
    assert_eq!(
        KernelKind::SingBox.embedded_version_file_name(),
        "version.txt"
    );
    assert_eq!(
        KernelKind::Mihomo.embedded_version_file_name(),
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
