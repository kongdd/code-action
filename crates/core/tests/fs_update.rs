use super::*;
use std::cell::RefCell;
#[cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt};

#[tokio::test]
async fn streams_utf8_characters_split_across_reads() {
    let text = "正在更新";
    let (first, rest) = text.as_bytes().split_at(1);
    let output = RefCell::new(String::new());
    stream_output(first.chain(rest), &|chunk| output.borrow_mut().push_str(&chunk)).await.unwrap();
    assert_eq!(output.into_inner(), text);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn moved_index_update_preserves_paths_and_omits_unknown_target() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("fs");
    fs::write(&binary, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\n").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    let settings = Settings { fs_binary: binary.to_str().unwrap().into(), ..Settings::default() };
    let source = Path::new("/tmp/旧 文件夹");
    let target = Path::new("/tmp/新 文件夹");

    for target in [None, Some(target)] {
        update_moved(&settings, source, target).await.unwrap();
        let args = fs::read_to_string(dir.path().join("fs.args")).unwrap();
        let expected = ["updatedb", "moved", "--", source.to_str().unwrap()]
            .into_iter().chain(target.and_then(Path::to_str)).collect::<Vec<_>>();
        assert_eq!(args.lines().collect::<Vec<_>>(), expected);
    }
}

#[cfg(unix)]
fn fake_fs(list: &str) -> (tempfile::TempDir, Settings) {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("fs");
    let script = format!(r#"#!/bin/sh
printf '%s\n' "$*" >> "$0.args"
if [ "$*" = 'machine list --json' ]; then
    {list}
elif [ "$2" = -- ] && [ -n "${{FS_CONFIG-}}${{NASFIND_CONFIG-}}" ]; then
    echo 'unexpected local config' >&2
    exit 1
else
    echo stdout
    echo stderr >&2
fi
"#);
    fs::write(&binary, script).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
    let settings = Settings { fs_binary: binary.to_str().unwrap().into(), ..Settings::default() };
    (dir, settings)
}

#[cfg(unix)]
#[tokio::test]
async fn update_runs_only_the_requested_commands_and_streams_output() {
    let (dir, mut settings) = fake_fs(r#"echo '[{"host":"nas"},{"host":"update"},{"host":"init"}]'"#);
    let log = dir.path().join("fs.args");
    for (target, host, expected) in [
        ("local", "nas", "updatedb\n"),
        ("nas", "nas", "machine list --json\nupdatedb -- nas\n"),
        ("nas", "update", "machine list --json\nupdatedb -- update\n"),
        ("nas", "init", "machine list --json\nupdatedb -- init\n"),
        ("sync", "list", "sync -- list\n"),
        ("sync", "select", "sync -- select\n"),
    ] {
        settings.nas_host = host.into();
        let output = RefCell::new(String::new());
        update(&settings, target, |chunk| output.borrow_mut().push_str(&chunk)).await.unwrap();
        let output = output.into_inner();
        assert!(output.contains("stdout") && output.contains("stderr"));
        assert_eq!(fs::read_to_string(&log).unwrap(), expected);
        fs::remove_file(&log).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn nas_update_requires_a_registered_remote_host() {
    for (list, message) in [
        (r#"echo '[{"host":"nas2"}]'"#, "未登记 NAS 主机 nas，请先运行 fs machine add nas"),
        (r#"echo '[{"host":"nas"}]'; echo failed >&2; exit 1"#, "failed"),
        ("echo invalid", "无法解析"),
    ] {
        let (dir, settings) = fake_fs(list);
        let error = update(&settings, "nas", |_| {}).await.unwrap_err();
        assert!(error.contains(message), "{error}");
        assert_eq!(fs::read_to_string(dir.path().join("fs.args")).unwrap(), "machine list --json\n");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn local_host_is_rejected_before_running_fs() {
    let (dir, mut settings) = fake_fs(r#"echo '[{"host":"local"}]'"#);
    settings.nas_host = "local".into();
    for target in ["nas", "sync"] {
        assert!(update(&settings, target, |_| {}).await.is_err());
    }
    assert!(!dir.path().join("fs.args").exists());
}
