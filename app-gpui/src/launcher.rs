use code_action_core::{
    actions::Mode,
    history::Item,
    store::{self, Storage, Store},
};
use gpui::{
    App, AppContext as _, Context, Entity, Pixels, Point, ScrollStrategy, Task,
    UniformListScrollHandle, Window,
};
use gpui_component::input::{InputEvent, InputState};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{runtime::Handle, sync::oneshot};

use crate::{desktop, index::IndexState, settings::SettingsView};

pub const MODES: [Mode; 3] = [Mode::Vscode, Mode::Zed, Mode::Fs];

pub fn mode_name(mode: Mode) -> (&'static str, &'static str) {
    match mode {
        Mode::Vscode => ("vscode", "vsc_action"),
        Mode::Zed => ("zed", "zed_action"),
        Mode::Fs => ("fs", "fs_action"),
    }
}

pub fn mode_by_key(key: &str) -> Option<Mode> {
    MODES.into_iter().find(|&mode| mode_name(mode).0 == key)
}

fn placeholder(mode: Mode) -> &'static str {
    match mode {
        Mode::Fs => "搜索全部索引，例如 *.pdf、soil rain、path:papers Kong",
        _ => "搜索最近打开的项目",
    }
}

// Canonical configuration wins when both files exist. Never overwrite an existing
// CLI/Tauri config or delete the preview file. Migrate only if canonical is absent.
fn load_shared_config(path: &Path) -> Result<Store, String> {
    let preview = path.with_file_name("config-gpui.json");
    let exists = path.try_exists().map_err(|e| e.to_string())?;
    let mut data = Storage::read(path)?;
    if !exists && preview.try_exists().map_err(|e| e.to_string())? {
        data = Storage::read(&preview)?;
        Storage::write(path, &data)?;
    }
    Ok(data)
}

fn write_config(
    path: &Path,
    store: &mut Store,
    aliases: Option<BTreeMap<String, String>>,
) -> Result<(), String> {
    let previous = aliases.map(|aliases| std::mem::replace(&mut store.settings.aliases, aliases));
    let result = Storage::write(path, store);
    if result.is_err()
        && let Some(previous) = previous
    {
        store.settings.aliases = previous;
    }
    result
}

pub struct Launcher {
    pub(crate) runtime: Handle,
    config_path: Result<PathBuf, String>,
    pub store: Store,
    pub mode: Mode,
    pub query: Entity<InputState>,
    pub items: Vec<Item>,
    pub selected: usize,
    pub(crate) pointer_position: Option<Point<Pixels>>,
    pub scroll: UniformListScrollHandle,
    pub(crate) scroll_remainder: Pixels,
    pub loading: bool,
    search: Option<(Task<()>, oneshot::Sender<()>)>,
    pub(crate) opening: bool,
    preference_save: Option<Task<()>>,
    hidden: bool,
    pub cut_path: Option<String>,
    pub auto_copy: bool,
    pub shortcut_status: Result<String, String>,
    pub settings: Option<SettingsView>,
    pub notice: Option<(String, bool)>,
    dismiss_notice: Option<Task<()>>,
    pub index: IndexState,
}

impl Launcher {
    pub fn new(runtime: Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = store::config_path()
            .ok_or_else(|| "无法定位配置目录".to_owned())
            .and_then(|path| load_shared_config(&path).map(|store| (path, store)));
        let (config_path, store) = match config {
            Ok((path, store)) => (Ok(path), store),
            Err(error) => (Err(error), Store::default()),
        };
        let notice = config_path.as_ref().err().map(|error| (error.clone(), true));
        let mode = mode_by_key(&store.preferences.mode).unwrap_or(Mode::Vscode);
        let query = cx.new(|cx| {
            let value =
                store.preferences.queries.get(mode_name(mode).0).cloned().unwrap_or_default();
            InputState::new(window, cx).placeholder(placeholder(mode)).default_value(value)
        });
        query.update(cx, |input, cx| input.focus(window, cx));
        cx.subscribe(&query, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) && this.remember_query(cx) {
                this.schedule_search(Duration::from_millis(180), cx);
                this.schedule_preference_save(cx);
            }
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.request_close(window, cx)).unwrap_or(true)
        });
        let mut was_active = false;
        cx.observe_window_activation(window, move |this, window, cx| {
            let active = window.is_window_active();
            let lost_focus = std::mem::replace(&mut was_active, active) && !active;
            if active {
                this.hidden = false;
                this.sync_cut_path(cx);
                #[cfg(target_os = "macos")]
                if let Some(error) = this.index.pending_cut_error.take() {
                    this.report(error, true, cx);
                }
            } else if lost_focus && !this.hidden && desktop::has_tray(cx) {
                this.minimize(window, cx);
            }
        })
        .detach();
        let mut this = Self {
            runtime,
            config_path,
            store,
            mode,
            query,
            items: Vec::new(),
            selected: 0,
            pointer_position: None,
            scroll: UniformListScrollHandle::new(),
            scroll_remainder: Pixels::ZERO,
            loading: false,
            search: None,
            opening: false,
            preference_save: None,
            hidden: false,
            cut_path: None,
            auto_copy: false,
            shortcut_status: Ok(String::new()),
            settings: None,
            notice,
            dismiss_notice: None,
            index: IndexState::default(),
        };
        this.sync_cut_path(cx);
        this.schedule_search(Duration::ZERO, cx);
        this
    }

    fn remember_query(&mut self, cx: &App) -> bool {
        let value = self.query.read(cx).value();
        let entry =
            self.store.preferences.queries.entry(mode_name(self.mode).0.into()).or_default();
        if entry.as_str() == value.as_ref() {
            return false;
        }
        *entry = value.to_string();
        true
    }

    fn schedule_preference_save(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(Duration::from_millis(400));
        self.preference_save = Some(cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| {
                if let Err(error) = this.save() {
                    this.report(error, true, cx);
                }
            });
        }));
    }

    pub fn save(&mut self) -> Result<(), String> {
        self.save_with_aliases(None)
    }

    pub(crate) fn save_with_aliases(
        &mut self,
        aliases: Option<BTreeMap<String, String>>,
    ) -> Result<(), String> {
        self.store.preferences.mode = mode_name(self.mode).0.into();
        let path = self.config_path.as_deref().map_err(Clone::clone)?;
        write_config(path, &mut self.store, aliases)
    }

    fn save_current(&mut self, cx: &App) -> Result<(), String> {
        self.remember_query(cx);
        self.save_with_aliases(self.draft_aliases(cx))
    }

    pub fn save_on_close(&mut self, cx: &App) {
        if let Err(error) = self.save_current(cx) {
            eprintln!("无法保存配置：{error}");
        }
    }

    pub fn report(&mut self, message: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.notice = Some((message.into(), error));
        let timer = cx.background_executor().timer(Duration::from_secs(if error { 8 } else { 3 }));
        self.dismiss_notice = Some(cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn change_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.save_aliases(cx);
        self.remember_query(cx);
        self.mode = mode;
        let key = mode_name(mode).0;
        let value = self.store.preferences.queries.get(key).cloned().unwrap_or_default();
        self.settings = None;
        self.query.update(cx, |input, cx| {
            input.set_placeholder(placeholder(mode), window, cx);
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
        self.schedule_search(Duration::ZERO, cx);
        self.schedule_preference_save(cx);
    }

    pub(crate) fn schedule_search(&mut self, delay: Duration, cx: &mut Context<Self>) {
        // Dropping both halves prevents obsolete results and cancels the fs subprocess.
        self.search = None;
        self.items.clear();
        self.selected = 0;
        self.scroll_remainder = Pixels::ZERO;
        self.loading = true;
        let store = self.store.clone();
        let mode = self.mode;
        let query = self.query.read(cx).value().to_string();
        let runtime = self.runtime.clone();
        let timer = cx.background_executor().timer(delay);
        let (cancel, receiver) = oneshot::channel();
        let task = cx.spawn(async move |entity, cx| {
            timer.await;
            let result = runtime
                .spawn(async move {
                    code_action_core::search(&store, mode, &query, Some(receiver)).await
                })
                .await
                .unwrap_or_else(|error| Err(error.to_string()));
            let _ = entity.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(items) => {
                        this.items = items;
                        this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    Err(error) => this.report(error, true, cx),
                }
                cx.notify();
            });
        });
        self.search = Some((task, cancel));
        cx.notify();
    }

    pub fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.save_aliases(cx);
            self.settings = None;
            self.query.update(cx, |input, cx| input.focus(window, cx));
            self.schedule_search(Duration::ZERO, cx);
        } else {
            let settings = SettingsView::new(&self.store.settings, window, cx);
            settings.focus.focus(window, cx);
            self.settings = Some(settings);
        }
        cx.notify();
    }

    pub(crate) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hidden = false;
        cx.activate(true);
        window.activate_window();
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(window, cx);
        if self.settings.is_none() {
            self.select_query(window, cx);
            self.schedule_search(Duration::ZERO, cx);
        }
    }

    pub fn select_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden || !window.is_visible() {
            self.show(window, cx);
        } else {
            self.minimize(window, cx);
        }
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if desktop::has_tray(cx) {
            self.minimize(window, cx);
            false
        } else {
            self.save_on_close(cx);
            true
        }
    }

    pub fn minimize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.save_current(cx) {
            self.report(error, true, cx);
        }
        self.hidden = true;
        self.auto_copy = false;
        #[cfg(target_os = "macos")]
        if desktop::has_tray(cx) {
            cx.hide();
            return;
        }
        window.minimize_window();
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn preview_migrates_only_when_shared_config_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let preview = dir.path().join("config-gpui.json");
        let mut old = Store::default();
        old.preferences.favorites.push("preview".into());
        Storage::write(&preview, &old).unwrap();
        let mut shared = load_shared_config(&path).unwrap();
        assert_eq!(shared.preferences.favorites, ["preview"]);
        assert!(path.exists());
        shared.preferences.favorites = vec!["canonical".into()];
        Storage::write(&path, &shared).unwrap();
        assert_eq!(load_shared_config(&path).unwrap().preferences.favorites, ["canonical"]);
        assert_eq!(Storage::read(&preview).unwrap().preferences.favorites, ["preview"]);
    }

    #[test]
    fn failed_save_restores_aliases_and_allows_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut store = Store::default();
        let previous = BTreeMap::from([("vscode".into(), "old".into())]);
        store.settings.aliases = previous.clone();
        Storage::write(&path, &store).unwrap();
        let draft = BTreeMap::from([("zed".into(), "new".into())]);

        let temp_path = path.with_extension("tmp");
        std::fs::create_dir(&temp_path).unwrap();
        assert!(write_config(&path, &mut store, Some(draft.clone())).is_err());
        assert_eq!(store.settings.aliases, previous);
        assert_eq!(Storage::read(&path).unwrap().settings.aliases, previous);

        std::fs::remove_dir(&temp_path).unwrap();
        write_config(&path, &mut store, Some(draft.clone())).unwrap();
        assert_eq!(store.settings.aliases, draft);
        assert_eq!(Storage::read(&path).unwrap().settings.aliases, draft);
    }

    #[test]
    fn corrupt_shared_config_is_not_replaced_by_preview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let preview = dir.path().join("config-gpui.json");
        std::fs::write(&path, b"broken").unwrap();
        Storage::write(&preview, &Store::default()).unwrap();
        assert!(load_shared_config(&path).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"broken");
    }
}
