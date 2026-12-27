use super::*;

#[test]
fn directory_opener_defaults_and_round_trips() {
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy.directory_opener, DirectoryOpener::System);

    for (value, opener) in [
        ("dirdeck", DirectoryOpener::DirDeck),
        ("explorer", DirectoryOpener::Explorer),
    ] {
        let chosen: Settings =
            serde_json::from_value(serde_json::json!({ "directoryOpener": value })).unwrap();
        assert_eq!(chosen.directory_opener, opener);
        assert_eq!(serde_json::to_value(&chosen).unwrap()["directoryOpener"], value);
    }
}

#[test]
fn legacy_fs_settings_drop_obsolete_paths_on_save() {
    let settings: Settings = serde_json::from_value(serde_json::json!({
        "fsBinary": "/opt/bin/fs",
        "nasHost": "user@server",
        "nasDatabaseDir": "/tmp/db",
        "fsSearchConfig": "/tmp/search.toml",
    })).unwrap();
    settings.validate().unwrap();
    let saved = serde_json::to_value(settings).unwrap();
    assert_eq!(saved["fsBinary"], "/opt/bin/fs");
    assert_eq!(saved["nasHost"], "user@server");
    assert!(saved.get("nasDatabaseDir").is_none());
    assert!(saved.get("fsSearchConfig").is_none());
}

#[test]
fn nas_host_must_be_remote() {
    let mut settings = Settings::default();
    assert_eq!(settings.nas_host, "nas");
    settings.validate().unwrap();
    for host in ["", " ", "na s", "nas\t", "-host", "local"] {
        settings.nas_host = host.into();
        assert!(settings.validate().is_err(), "{host:?}");
    }
}

#[test]
fn legacy_shortcuts_remain_enabled() {
    let shortcut: Shortcut = serde_json::from_value(serde_json::json!({
        "accelerator": "Command+Control+E", "action": "fs", "autoCopy": false,
    })).unwrap();
    assert!(shortcut.enabled);
    assert!(shortcut.is_active());
    assert!(Settings::default().shortcuts.iter().all(Shortcut::is_active));
}

#[test]
fn disabled_or_empty_shortcuts_are_inactive() {
    let mut shortcut = Settings::default().shortcuts.remove(0);
    shortcut.enabled = false;
    assert!(!shortcut.is_active());
    let json = serde_json::to_string(&shortcut).unwrap();
    assert!(!serde_json::from_str::<Shortcut>(&json).unwrap().enabled);
    shortcut.enabled = true;
    shortcut.accelerator = "  ".into();
    assert!(!shortcut.is_active());
}

#[test]
fn default_shortcuts_follow_the_platform() {
    let shortcuts = Settings::default().shortcuts;
    let prefix = if cfg!(target_os = "macos") {
        "Command+Control"
    } else {
        "Control+Alt"
    };
    for (action, key) in [("fs", "E"), ("zed", "Z"), ("vscode", "C")] {
        let shortcut = shortcuts.iter().find(|item| item.action == action).unwrap();
        assert_eq!(shortcut.accelerator, format!("{prefix}+{key}"));
    }
}

#[test]
fn round_trip_and_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let mut storage = Storage::load(path.clone()).unwrap();
    let mut data = storage.data.clone();
    data.preferences.favorites.push("/tmp/中文 项目".into());
    data.preferences.queries.insert("fs".into(), "*.pdf".into());
    data.settings.shortcuts[0].auto_copy = true;
    data.settings.shortcuts[1].enabled = false;
    data.settings.aliases.insert("fs".into(), "文件".into());
    storage.save(data).unwrap();
    let loaded = Storage::load(path).unwrap();
    assert_eq!(loaded.data.preferences.favorites, ["/tmp/中文 项目"]);
    assert_eq!(loaded.data.preferences.queries["fs"], "*.pdf");
    assert_eq!(loaded.data.settings.code, "code");
    assert!(loaded.data.settings.shortcuts[0].auto_copy);
    assert!(!loaded.data.settings.shortcuts[1].enabled);
    assert_eq!(loaded.data.settings.aliases["fs"], "文件");
}

#[test]
fn legacy_shortcuts_migrate_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::write(&path, r#"{"settings":{"shortcuts":[]}}"#).unwrap();
    let mut storage = Storage::load(path.clone()).unwrap();
    assert!(storage.data.settings.clipboard_shortcuts_added);
    #[cfg(target_os = "macos")]
    assert_eq!(storage.data.settings.shortcuts.len(), 2);
    let mut data = storage.data.clone();
    data.settings.shortcuts.clear();
    storage.save(data).unwrap();
    assert!(Storage::load(path).unwrap().data.settings.shortcuts.is_empty());
}

#[test]
fn damaged_configuration_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::write(&path, b"{broken").unwrap();
    assert!(Storage::load(path.clone()).is_err());
    assert_eq!(fs::read(path).unwrap(), b"{broken");
}
