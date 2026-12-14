fn main() {
    tauri_build::build();

    // Android 15（API 35）起，设备可能使用 16 KB 页大小。
    // 未按 16 KB 对齐的 .so 在这类设备上**无法加载**（`dlopen` 直接失败），
    // 应用会在启动时崩溃。
    //
    // 默认 NDK 链接出来的是 4 KB 对齐，因此这里显式指定页大小。
    // 内嵌的 libbox.so（Go 编译的 gomobile 产物）本身已经是 16 KB 对齐
    // （实测 LOAD 段对齐 0x4000），不需要额外处理。
    //
    // `common-page-size` 一并设置：部分工具链下只设 `max-page-size`
    // 会让 `.bss` 之类的段仍按 4 KB 对齐。
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target == "android" {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        println!("cargo:rustc-link-arg=-Wl,-z,common-page-size=16384");
    }
}
