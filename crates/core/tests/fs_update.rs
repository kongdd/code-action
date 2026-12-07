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
