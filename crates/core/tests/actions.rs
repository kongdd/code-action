use super::*;

#[cfg(target_os = "macos")]
#[test]
fn native_file_clipboard_preserves_files_and_folders() {
    use std::{os::unix::fs::MetadataExt, path::PathBuf, time::SystemTime};

    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::NSString;

    objc2::rc::autoreleasepool(|_| {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("中文 file #%.txt");
        std::fs::write(&file, "clipboard test").unwrap();
        let board = NSPasteboard::pasteboardWithUniqueName();
        for path in [file.as_path(), dir.path()] {
            write_file_to_pasteboard(&board, path, true).unwrap();
            let items = board.pasteboardItems().unwrap().to_vec();
            let [item] = items.as_slice() else { panic!("expected one pasteboard item") };
            let data = item.stringForType(&NSString::from_str("com.code-action.cut-file")).unwrap();
            let (actual, (identity, created)): (PathBuf, ((u64, u64), Option<SystemTime>)) =
                serde_json::from_str(&data.to_string()).unwrap();
            let metadata = std::fs::symlink_metadata(path).unwrap();
            assert_eq!(actual, path);
            assert_eq!(identity, (metadata.dev(), metadata.ino()));
            assert_eq!(created, metadata.created().ok());
            assert_eq!(read_cut_path(&board).as_deref(), path.to_str());
            let value = item.stringForType(unsafe { NSPasteboardTypeFileURL }).unwrap();
            let url = url::Url::parse(&value.to_string()).unwrap();
            assert_eq!(url.to_file_path().unwrap(), path);
            assert!(board
                .propertyListForType(&NSString::from_str("NSFilenamesPboardType"))
                .is_some());
            write_file_to_pasteboard(&board, path, false).unwrap();
            let value = board.stringForType(unsafe { NSPasteboardTypeFileURL }).unwrap();
            assert_eq!(url::Url::parse(&value.to_string()).unwrap().to_file_path().unwrap(), path);
            assert!(board
                .propertyListForType(&NSString::from_str("NSFilenamesPboardType"))
                .is_some());
            assert!(board.stringForType(&NSString::from_str("com.code-action.cut-file")).is_none());
            assert!(read_cut_path(&board).is_none());
        }
        write_file_to_pasteboard(&board, &file, true).unwrap();
        std::fs::rename(&file, dir.path().join("moved")).unwrap();
        assert!(read_cut_path(&board).is_none());
        board.clearContents();
    });
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn cut_reference_follows_files_and_directories() {
    use objc2_foundation::{NSString, NSURL};

    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("destination");
    std::fs::create_dir(&destination).unwrap();
    let file = dir.path().join("file.txt");
    let folder = dir.path().join("folder");
    std::fs::write(&file, "cut test").unwrap();
    std::fs::create_dir(&folder).unwrap();

    for source in [file, folder] {
        let cut = objc2::rc::autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(source.to_str().unwrap()));
            CutFile {
                path: source.clone(),
                identity: file_identity(&std::fs::symlink_metadata(&source).unwrap()),
                reference: url.fileReferenceURL(),
            }
        });
        let target = destination.join(source.file_name().unwrap());
        std::fs::rename(&source, &target).unwrap();
        // Recreating the old path must not hide the move.
        std::fs::write(&source, "replacement").unwrap();
        let (old, new) = tokio::time::timeout(Duration::from_secs(2), cut.wait_for_move())
            .await.unwrap().unwrap();
        assert_eq!(old, source);
        assert_eq!(new.unwrap().canonicalize().unwrap(), target.canonicalize().unwrap());
    }
}

#[test]
fn clipboard_path_requires_existing_absolute_local_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    assert_eq!(clipboard_path(&format!("  {path}\n")).unwrap(), path);
    assert!(clipboard_path("").is_err());
    assert!(clipboard_path("relative/path").is_err());
    assert!(clipboard_path("ssh://host/path").is_err());
    assert!(clipboard_path(dir.path().join("missing").to_str().unwrap()).is_err());
}

#[test]
fn clipboard_shortcuts_select_the_requested_editor() {
    assert!(matches!(clipboard_shortcut_action("clipboard-vscode"), Some(Action::Vscode)));
    assert!(matches!(clipboard_shortcut_action("clipboard-zed"), Some(Action::Zed)));
    assert!(clipboard_shortcut_action("vscode").is_none());
}

#[test]
fn default_action_prefers_remote_address_over_search_mode() {
    use Action::{Default, Vscode, Zed};
    assert!(matches!(resolve_action(Default, Mode::Vscode, "ssh://host/project"), Zed));
    assert!(matches!(resolve_action(Default, Mode::Zed, "vscode-remote://host/project"), Vscode));
    assert!(matches!(resolve_action(Default, Mode::Zed, "/project"), Zed));
    assert!(matches!(resolve_action(Default, Mode::Fs, "/project"), Default));
    assert!(matches!(resolve_action(Vscode, Mode::Zed, "/project"), Vscode));
}

#[test]
fn query_flags_precede_expression_and_preserve_quotes() {
    assert_eq!(locate_args(r#"soil -i path:"A B" -p rain"#),
        ["locate", "--json", "-n", "200", "-p", "--", r#"soil path:"A B" rain"#]);
    for (query, flag, value) in [
        ("-c fs.toml soil", "-c", "fs.toml"),
        ("--config fs.toml soil", "--config", "fs.toml"),
        ("-m nas soil", "-m", "nas"),
        ("soil -m local", "-m", "local"),
        ("--machine nas soil", "--machine", "nas"),
        ("-d github soil", "-d", "github"),
        ("soil -d github", "-d", "github"),
        ("--ext pdf soil", "--ext", "pdf"),
    ] {
        assert_eq!(locate_args(query), ["locate", "--json", "-n", "200", flag, value, "--", "soil"]);
    }
    for query in ["", "  -i  ", "--machine nas", "-d github", "soil -m", "soil -d -p"] {
        assert!(locate_args(query).is_empty(), "{query}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn locate_reads_fs_json() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fs");
    std::fs::write(&script, r#"#!/bin/sh
[ "$*" = 'locate --json -n 200 -m nas -d github -- soil' ] || exit 1
echo '[{"path":"/repo/soil.pdf"}]'
"#).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let settings = Settings { fs_binary: script.to_string_lossy().into_owned(), ..Settings::default() };
    let files = locate(&settings, "-m nas soil -d github", None).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "/repo/soil.pdf");
}

#[cfg(unix)]
#[tokio::test]
async fn cancelled_and_timed_out_searches_terminate_the_process() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fs");
    let pidfile = dir.path().join("pid");
    std::fs::write(&script, format!("#!/bin/sh\necho $$ > '{}'; exec sleep 30\n", pidfile.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let settings = Settings { fs_binary: script.to_string_lossy().into_owned(), ..Settings::default() };

    for cancel_search in [true, false] {
        let _ = std::fs::remove_file(&pidfile);
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let task = tokio::spawn({
            let settings = settings.clone();
            async move { locate(&settings, "query", Some(receiver)).await }
        });
        let pid = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Ok(pid) = std::fs::read_to_string(&pidfile) {
                    if let Ok(pid) = pid.trim().parse::<u32>() { break pid; }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        let sender = if cancel_search {
            sender.send(()).unwrap();
            None
        } else {
            Some(sender)
        };
        let error = task.await.unwrap().unwrap_err();
        drop(sender);
        assert!(error.contains(if cancel_search { "取消" } else { "超时" }), "{error}");
        tokio::time::timeout(Duration::from_secs(2), async {
            while std::process::Command::new("kill").args(["-0", &pid.to_string()])
                .stderr(Stdio::null()).status().unwrap().success() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("搜索进程未退出");
    }
}

#[test]
fn remote_uri_is_a_single_argument() {
    let target = "vscode-remote://ssh-remote+host/home/A%20B";
    let cmd = editor("code", target);
    let args: Vec<_> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, ["--folder-uri", target]);
}

#[test]
fn vscode_ssh_targets_convert_to_zed_uris() {
    assert_eq!(zed_ssh_target("vscode-remote://ssh-remote+my-host/home/A%20B").unwrap(),
        "ssh://my-host/home/A%20B");
    assert_eq!(zed_ssh_target("vscode-remote://ssh-remote+7b22686f73744e616d65223a22616c696365406578616d706c652e636f6d227d/home/a").unwrap(),
        "ssh://alice@example.com/home/a");
    assert!(zed_ssh_target("vscode-remote://wsl+Ubuntu/home/a").is_err());
    assert!(zed_ssh_target("vscode-remote://ssh-remote+/home/a").is_err());
}

#[test]
fn zed_ssh_uri_is_passed_without_vscode_flags() {
    let target = "ssh://alice@example.com:2222/home/A%20B";
    let cmd = editor("zed", target);
    let args: Vec<_> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, [target]);
}

#[test]
fn workspace_uses_file_uri_flag() {
    let cmd = editor("code", "vscode-remote://host/a.code-workspace");
    let args: Vec<_> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, ["--file-uri", "vscode-remote://host/a.code-workspace"]);
}
