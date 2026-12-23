#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct HelperGuard(Child);
impl Drop for HelperGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(stream: &mut UnixStream, value: Value) -> Value {
    let mut payload = serde_json::to_vec(&value).unwrap();
    payload.push(b'\n');
    stream.write_all(&payload).unwrap();
    stream.flush().unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(line.trim()).unwrap()
}

fn short_tmp_dir(tag: &str) -> PathBuf {
    let dir = PathBuf::from(format!("/tmp/sbw-helper-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn lease_connection_stops_kernel_and_passes_owner_env() {
    let root = short_tmp_dir("it");
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    let config = work.join("config.json");
    fs::write(&config, "{}").unwrap();

    let fake_kernel = root.join("sing-box");
    let env_file = work.join("env.txt");
    fs::write(
        &fake_kernel,
        format!(
            "#!/bin/sh\nprintf '%s:%s' \"$SUDO_UID\" \"$SUDO_GID\" > '{}'\ntrap 'exit 0' TERM INT\nwhile true; do sleep 0.1; done\n",
            env_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake_kernel, fs::Permissions::from_mode(0o755)).unwrap();

    let socket = root.join("helper.sock");
    let helper_bin = env!("CARGO_BIN_EXE_singbox-tun-helper");
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    let child = Command::new(helper_bin)
        .args([
            "--serve",
            "--socket",
            socket.to_str().unwrap(),
            "--owner-uid",
            &uid.to_string(),
            "--owner-gid",
            &gid.to_string(),
            "--kernel",
            fake_kernel.to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _guard = HelperGuard(child);

    let deadline = Instant::now() + Duration::from_secs(4);
    let mut ping_stream = loop {
        match UnixStream::connect(&socket) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(err) => panic!("helper socket not ready: {err}"),
        }
    };
    let ping = request(&mut ping_stream, json!({"action": "ping"}));
    assert_eq!(ping["ok"], true);
    assert_eq!(ping["protocol"], 1);
    assert!(ping["kernel_sha256"]
        .as_str()
        .is_some_and(|v| v.len() == 64));
    drop(ping_stream);

    let mut lease = UnixStream::connect(&socket).unwrap();
    let started = request(
        &mut lease,
        json!({
            "action": "start",
            "config_path": config.to_string_lossy(),
            "work_dir": work.to_string_lossy(),
        }),
    );
    assert_eq!(started["ok"], true, "start failed: {started}");
    let pid = started["pid"].as_u64().unwrap() as i32;
    assert!(pid > 0);

    let env_deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let env_text = fs::read_to_string(&env_file).unwrap_or_default();
        if env_text == format!("{uid}:{gid}") {
            break;
        }
        if Instant::now() >= env_deadline {
            panic!("kernel did not receive SUDO_UID/SUDO_GID, got {env_text:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let mut status_stream = UnixStream::connect(&socket).unwrap();
    let status = request(&mut status_stream, json!({"action": "status"}));
    assert_eq!(status["ok"], true);
    assert_eq!(status["running"], true, "status: {status}");
    assert_eq!(status["pid"], pid);
    drop(status_stream);

    // 关闭租约连接 = GUI 退出/崩溃；helper 必须自行停止并回收内核。
    drop(lease);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut status_stream = UnixStream::connect(&socket).unwrap();
        let status = request(&mut status_stream, json!({"action": "status"}));
        if status["running"] == false {
            break;
        }
        if Instant::now() >= deadline {
            panic!("kernel still running after lease closed: {status}");
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    assert!(!alive, "kernel pid {pid} should have been reaped");
    let _ = fs::remove_dir_all(&root);
}
