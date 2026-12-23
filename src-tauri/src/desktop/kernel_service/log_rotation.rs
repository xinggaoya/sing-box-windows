//! sing-box.log 按大小滚动。
//!
//! 背景：sing-box 内核不支持原生日志轮转，而应用把内核 `log.output` 固定指向
//! `<work_dir>/sing-box/sing-box.log`（见 `singbox/common.rs`），长期运行会无限增长。
//! 这里在每次启动内核前、以及守护循环的周期性检查里检查大小并按份滚动，
//! 保留近期 N 份用于排障。

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

/// 单文件大小阈值（超过即触发滚动）。10MB。
pub const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
/// 历史保留份数（不含当前文件）。即最多保留 sing-box.log + .1 + .2 + .3。
pub const ROTATE_KEEP: usize = 3;

/// 若当前日志文件达到阈值，按 `.1`、`.2`、… 的后缀滚动，保留 `ROTATE_KEEP` 份。
///
/// 实现要点：
/// - **copytruncate 语义**（不是 rename）：先把当前内容复制到 `.1`，再把原文件
///   **原地截断为 0 字节**。这与 Unix 的 copytruncate 是同一思路。
/// - 任何 IO 错误都不向上抛：日志滚动失败不应阻塞内核启动，仅记录警告。
///
/// ## 为什么不用 rename 滚动（Windows 上的硬约束）
///
/// 最初的实现是把 `sing-box.log` **重命名**为 `sing-box.log.1`。这在 Unix 上没问题，
/// 但在 Windows 上**必然失败**：
///
/// - 内核用 Go 打开日志文件，Go 在 Windows 上以
///   `sharemode = FILE_SHARE_READ | FILE_SHARE_WRITE` 打开（**不含 `FILE_SHARE_DELETE`**，
///   见 Go 源码 `src/syscall/syscall_windows.go`）；
/// - Windows 上没有 `FILE_SHARE_DELETE` 就**不允许重命名/删除**该文件，
///   句柄仍被内核持有时会返回 `ERROR_SHARING_VIOLATION`（WinError 32
///   「另一个程序正在使用此文件」）。
///
/// 实测：内核运行期间滚动会静默失败 → 日志继续无限增长（issue #60 报的就是
/// 「sing-box.log 文件无限增长、磁盘 IO 过高」）。而守护循环里的滚动
/// （`kernel_service/guard.rs`，每 6 小时一次）恰好发生在**内核运行期间**。
///
/// copytruncate 不需要重命名被占用的文件，因此在内核仍持有句柄时也能完成。
pub fn rotate_if_needed(log_path: &Path) {
    let size = match fs::metadata(log_path) {
        Ok(meta) => meta.len(),
        Err(_) => return, // 文件不存在，无需滚动
    };
    if size < MAX_LOG_BYTES {
        return;
    }

    info!(
        "sing-box.log 达到 {} 字节，开始滚动保留 {} 份",
        size, ROTATE_KEEP
    );

    if let Err(err) = rotate_inner(log_path, ROTATE_KEEP) {
        warn!("sing-box.log 滚动失败（已忽略，不影响启动）: {}", err);
    }
}

/// copytruncate 滚动的内部实现。
///
/// 步骤：
/// 1. 删除最旧的 `.N`（如果存在）；
/// 2. 从 `.N-1` 起依次向后**复制**（而非重命名）到 `.N`；
/// 3. 把当前文件内容复制到 `.1`；
/// 4. 把当前文件截断为 0 字节（内核持有的句柄仍指向同一文件，后续写入继续追加）。
///
/// 历史份用「复制」而非「重命名」是因为历史份没有被任何进程打开，
/// 但**统一用复制**能保证「当前文件」这一步也不依赖重命名 —— 而重命名正是
/// Windows 上失败的那一步。
fn rotate_inner(log_path: &Path, keep: usize) -> std::io::Result<()> {
    // 删除最旧的 .N（如果存在）
    let oldest = rotated_path(log_path, keep);
    if oldest.exists() {
        fs::remove_file(&oldest)?;
    }

    // 从 .N-1 起依次向后续编号复制：.N-1 -> .N, ..., .1 -> .2
    for idx in (1..keep).rev() {
        let from = rotated_path(log_path, idx);
        let to = rotated_path(log_path, idx + 1);
        if from.exists() {
            copy_file(&from, &to)?;
        }
    }

    // 当前文件 -> .1
    let first = rotated_path(log_path, 1);
    copy_file(log_path, &first)?;

    // 原地截断当前文件：内核持有的句柄继续写入同一个文件，
    // 文件长度回到 0，磁盘占用随之释放。
    truncate_file(log_path)?;

    Ok(())
}

/// 把 `from` 的内容复制到 `to`（覆盖写）。
fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = fs::File::open(from)?;
    let mut target = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(to)?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        target.write_all(&buffer[..read])?;
    }
    target.flush()
}

/// 把文件截断为 0 字节。
///
/// 单独打开（而非复用 `copy_file` 的句柄）是为了让内核已持有的句柄
/// 完全不受影响：Windows 上两个句柄可以并存，内核继续往同一文件追加。
///
/// 关于内核后续写入的位置：上游用 `os.O_APPEND` 打开日志文件，Go 在 Windows 上
/// 把它映射为 `FILE_APPEND_DATA`（**不是** `GENERIC_WRITE`），该标志保证每次写入
/// 都落在**文件末尾**。截断后文件末尾即 0 字节处，因此内核的下一条日志会写在
/// 偏移 0，不会残留空洞。
fn truncate_file(path: &Path) -> std::io::Result<()> {
    let file = OpenOptions::new().write(true).open(path)?;
    file.set_len(0)
}

fn rotated_path(log_path: &Path, index: usize) -> PathBuf {
    let mut name = log_path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}", index));
    log_path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;

    fn write_file(path: &Path, bytes: usize) {
        let mut f = fs::File::create(path).unwrap();
        f.write_all(&vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn does_not_rotate_when_under_threshold() {
        let dir = std::env::temp_dir().join(format!("logrot-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("sing-box.log");
        write_file(&log, 100);

        rotate_if_needed(&log);

        assert!(log.exists());
        assert!(!rotated_path(&log, 1).exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rotates_when_over_threshold_and_keeps_n() {
        let dir = std::env::temp_dir().join(format!("logrot-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("sing-box.log");
        // 构造一个超过阈值的文件
        write_file(&log, (MAX_LOG_BYTES + 1) as usize);

        rotate_if_needed(&log);

        // copytruncate 语义：原文件**仍然存在**（内核句柄仍指向它），
        // 但已被截断为 0 字节；历史内容落在 .1。
        assert!(log.exists(), "原文件应保留（内核仍持有其句柄）");
        assert_eq!(
            fs::metadata(&log).unwrap().len(),
            0,
            "原文件应被截断为 0 字节"
        );
        assert!(rotated_path(&log, 1).exists());
        assert_eq!(
            fs::metadata(rotated_path(&log, 1)).unwrap().len(),
            MAX_LOG_BYTES + 1,
            "历史份应保留滚动前的完整内容"
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn keeps_at_most_n_rotated_files() {
        let dir = std::env::temp_dir().join(format!("logrot-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("sing-box.log");

        // 预置 .1 .2 .3（已满）+ 一个超过阈值的当前文件
        for i in 1..=ROTATE_KEEP {
            write_file(&rotated_path(&log, i), 10);
        }
        write_file(&log, (MAX_LOG_BYTES + 1) as usize);

        rotate_if_needed(&log);

        // 滚动后：旧 .3 被删除，新链为 .1(原当前) .2(原.1) .3(原.2)
        for i in 1..=ROTATE_KEEP {
            assert!(rotated_path(&log, i).exists(), "应存在 .{}", i);
        }
        assert!(
            !rotated_path(&log, ROTATE_KEEP + 1).exists(),
            "不应保留超出份数"
        );
        assert!(log.exists(), "原文件应保留");
        assert_eq!(fs::metadata(&log).unwrap().len(), 0, "原文件应被截断");
        fs::remove_dir_all(&dir).ok();
    }

    /// copytruncate 的关键性质：滚动**不重命名**当前文件。
    ///
    /// Windows 上内核用 Go 持有日志句柄（`FILE_SHARE_READ|FILE_SHARE_WRITE`，
    /// 不含 `FILE_SHARE_DELETE`），重命名该文件必然返回
    /// `ERROR_SHARING_VIOLATION`（WinError 32）——这正是 issue #60 里
    /// 「sing-box.log 无限增长」的根因。此处模拟「文件被其它句柄占用」，
    /// 验证滚动仍能完成（rename 方案在这里会失败）。
    #[test]
    fn rotation_succeeds_while_another_handle_is_open() {
        let dir = std::env::temp_dir().join(format!("logrot-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("sing-box.log");
        write_file(&log, (MAX_LOG_BYTES + 1) as usize);

        // 模拟内核持有的句柄（Windows 下共享模式不含 DELETE）
        let held = OpenOptions::new().read(true).open(&log).unwrap();

        rotate_if_needed(&log);

        assert_eq!(
            fs::metadata(&log).unwrap().len(),
            0,
            "文件被占用时仍应能截断"
        );
        assert!(rotated_path(&log, 1).exists(), "历史份应已生成");

        drop(held);
        fs::remove_dir_all(&dir).ok();
    }

    /// 滚动后内核继续追加写入，不应丢失后续内容。
    ///
    /// 上游用 `os.O_APPEND` 打开日志（Windows 上映射为 `FILE_APPEND_DATA`），
    /// 写入总是落在文件末尾；截断后末尾即 0 字节处，因此新日志紧跟在偏移 0，
    /// **不会残留空洞**（若用 `GENERIC_WRITE` 打开则会写入旧偏移处留出空洞，
    /// 但那不是上游的打开方式）。
    #[test]
    fn kernel_can_keep_appending_after_rotation() {
        let dir = std::env::temp_dir().join(format!("logrot-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("sing-box.log");
        write_file(&log, (MAX_LOG_BYTES + 1) as usize);

        rotate_if_needed(&log);

        // 模拟内核继续往同一个文件追加（O_APPEND 语义）
        let mut f = OpenOptions::new().append(true).open(&log).unwrap();
        f.write_all(b"new log line\n").unwrap();
        f.flush().unwrap();
        drop(f);

        let content = fs::read_to_string(&log).unwrap();
        assert_eq!(
            content, "new log line\n",
            "截断后追加写入应从偏移 0 开始且无空洞"
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_noop() {
        let dir = std::env::temp_dir().join(format!("logrot-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("does-not-exist.log");
        // 不应 panic
        rotate_if_needed(&log);
        fs::remove_dir_all(&dir).ok();
    }

    // 简易唯一标识，避免并发测试目录冲突（不引入 uuid 依赖）。
    //
    // 只用纳秒时间戳在 macOS 上不够：并行测试线程可能在同一时钟粒度内
    // 取到相同值，导致一个用例的 `remove_dir_all` 删掉另一个用例的目录。
    // 追加进程内原子序号保证唯一。
    fn uuid_like() -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        format!("{:x}-{:x}", nanos, seq)
    }
}
