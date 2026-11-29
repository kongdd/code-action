use super::*;

#[test]
fn config_path_matches_tauri_identifier() {
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(config["identifier"], code_action_core::store::APP_ID);
    assert!(config["app"].get("appDirectoriesOverride").is_none());
    let mut context = tauri::test::mock_context(tauri::test::noop_assets());
    context.config_mut().identifier = config["identifier"].as_str().unwrap().into();
    let app = tauri::test::mock_builder().build(context).unwrap();
    assert_eq!(config_path(), Some(app.path().app_config_dir().unwrap().join("config.json")));
}

#[test]
fn shortcut_payload_matches_frontend() {
    let payload = ShortcutPayload { mode: "fs".into(), auto_copy: true };
    assert_eq!(serde_json::to_value(payload).unwrap(), serde_json::json!({
        "mode": "fs", "autoCopy": true,
    }));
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

#[test]
fn default_shortcuts_are_valid_and_unique() {
    let mut ids = std::collections::HashSet::new();
    for shortcut in Settings::default().shortcuts {
        assert!(ids.insert(shortcut.accelerator.parse::<Hotkey>().unwrap().id()));
    }
}
