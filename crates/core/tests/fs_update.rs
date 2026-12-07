use super::*;
use std::cell::RefCell;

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
    use std::os::unix::fs::PermissionsExt;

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

#[test]
fn nas_database_sync_does_not_publish_until_all_files_are_staged() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let local = destination.path().join("index.db");
    let invalid = source.path().join("invalid.db");
    fs::write(&local, "old index").unwrap();
    fs::write(source.path().join("index.db"), "new index").unwrap();
    fs::write(source.path().join("config.toml"), "not a database").unwrap();
    fs::create_dir(&invalid).unwrap();

    assert!(copy_fs_databases(source.path(), destination.path()).is_err());
    assert_eq!(fs::read_to_string(&local).unwrap(), "old index");
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);

    fs::remove_dir(&invalid).unwrap();
    copy_fs_databases(source.path(), destination.path()).unwrap();
    assert_eq!(fs::read_to_string(&local).unwrap(), "new index");
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
}
