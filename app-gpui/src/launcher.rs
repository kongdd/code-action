use code_action_core::{
    actions::{self, Action, Mode},
    fs_update,
    history::{self, Item},
    store::{self, Storage, Store},
};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, ScrollStrategy, Task,
    UniformListScrollHandle, Window, Point, Pixels,
};
use gpui_component::input::{InputEvent, InputState};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{Mutex, mpsc, oneshot},
};

use crate::{desktop, settings::SettingsView};

pub const MODES: [Mode; 3] = [Mode::Vscode, Mode::Zed, Mode::Fs];

pub fn mode_name(mode: Mode) -> (&'static str, &'static str) {
    match mode {
        Mode::Vscode => ("vscode", "vsc_action"),
        Mode::Zed => ("zed", "zed_action"),
        Mode::Fs => ("fs", "fs_action"),
    }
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

#[derive(Clone, Copy)]
pub enum ItemCommand {
    Open(Action),
    Pin,
    CopyFile,
    #[cfg(target_os = "macos")]
    CutFile,
    CopyPath,
    CopyLinuxPath,
    RemoveHistory,
}

pub struct Launcher {
    runtime: Handle,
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
    opening: bool,
    preference_save: Option<Task<()>>,
    hidden: bool,
    pub cut_path: Option<String>,
    #[cfg(target_os = "macos")]
    pending_cut_error: Option<String>,
    pub auto_copy: bool,
    pub shortcut_status: Result<String, String>,
    pub settings: Option<SettingsView>,
    pub notice: Option<(String, bool)>,
    dismiss_notice: Option<Task<()>>,
    pub updating: bool,
    index_lock: Arc<Mutex<()>>,
    pub index_status: String,
    pub index_output: VecDeque<String>,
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
        let mode = MODES
            .into_iter()
            .find(|mode| mode_name(*mode).0 == store.preferences.mode)
            .unwrap_or(Mode::Vscode);
        let query = cx.new(|cx| {
            let value =
                store.preferences.queries.get(mode_name(mode).0).cloned().unwrap_or_default();
            InputState::new(window, cx).placeholder(placeholder(mode)).default_value(value)
        });
        query.update(cx, |input, cx| input.focus(window, cx));
        cx.subscribe_in(&query, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) && this.remember_query(cx) {
                this.schedule(Duration::from_millis(180), window, cx);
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
                if let Some(error) = this.pending_cut_error.take() {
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
            #[cfg(target_os = "macos")]
            pending_cut_error: None,
            auto_copy: false,
            shortcut_status: Ok(String::new()),
            settings: None,
            notice,
            dismiss_notice: None,
            updating: false,
            index_lock: Arc::default(),
            index_status: "选择更新目标。".into(),
            index_output: VecDeque::new(),
        };
        this.sync_cut_path(cx);
        this.schedule(Duration::ZERO, window, cx);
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
        self.store.preferences.mode = mode_name(self.mode).0.into();
        let path = self.config_path.as_deref().map_err(Clone::clone)?;
        Storage::write(path, &self.store)
    }

    fn save_current(&mut self, cx: &App) -> Result<(), String> {
        self.remember_query(cx);
        self.remember_aliases(cx);
        self.save()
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
        self.store.preferences.mode = key.into();
        let value = self.store.preferences.queries.get(key).cloned().unwrap_or_default();
        self.settings = None;
        self.query.update(cx, |input, cx| {
            input.set_placeholder(placeholder(mode), window, cx);
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
        self.schedule(Duration::ZERO, window, cx);
        self.schedule_preference_save(cx);
    }

    pub fn schedule(&mut self, delay: Duration, window: &Window, cx: &mut Context<Self>) {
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
        let task = cx.spawn_in(window, async move |entity, cx| {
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
            self.schedule(Duration::ZERO, window, cx);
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
            self.schedule(Duration::ZERO, window, cx);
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

    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = index.min(self.items.len().saturating_sub(1));
        if self.selected != index {
            self.selected = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub fn item_command(
        &mut self,
        index: usize,
        command: ItemCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.items.get(index) else { return };
        let path = item.path.clone();
        match command {
            ItemCommand::Open(action) => self.open(action, path, window, cx),
            #[cfg(target_os = "macos")]
            ItemCommand::CutFile => self.cut_file(path, window, cx),
            ItemCommand::Pin => {
                let favorites = &mut self.store.preferences.favorites;
                if let Some(index) = favorites.iter().position(|entry| *entry == path) {
                    favorites.remove(index);
                } else {
                    favorites.insert(0, path);
                }
                self.save_and_search(window, cx);
            }
            ItemCommand::CopyPath | ItemCommand::CopyLinuxPath => {
                let text = if matches!(command, ItemCommand::CopyLinuxPath) {
                    path.replace('\\', "/")
                } else {
                    path
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.sync_cut_path(cx);
                self.report("已复制路径", false, cx);
            }
            ItemCommand::CopyFile | ItemCommand::RemoveHistory => {
                let settings = self.store.settings.clone();
                let remove = matches!(command, ItemCommand::RemoveHistory);
                let job = self.runtime.spawn_blocking(move || {
                    if remove {
                        history::remove(&settings, &path)
                    } else {
                        actions::copy_file(&path)
                    }?;
                    Ok::<_, String>(path)
                });
                cx.spawn_in(window, async move |entity, cx| {
                    let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
                    let _ = cx.update(|window, cx| {
                        entity.update(cx, |this, cx| match result {
                            Ok(path) if remove => {
                                this.store.preferences.favorites.retain(|entry| *entry != path);
                                this.save_and_search(window, cx);
                            }
                            Ok(_) => {
                                this.sync_cut_path(cx);
                                this.report(if cfg!(target_os = "macos") { "已复制 · Finder ⌘V" } else { "已复制文件" }, false, cx);
                            }
                            Err(error) => this.report(error, true, cx),
                        })
                    });
                })
                .detach();
            }
        }
    }

    fn sync_cut_path(&mut self, _cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        {
            let path = actions::clipboard_cut_path();
            if self.cut_path != path {
                self.cut_path = path;
                _cx.notify();
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn cut_file(&mut self, path: String, window: &Window, cx: &mut Context<Self>) {
        let cut = match actions::cut_file(&path) {
            Ok(cut) => cut,
            Err(error) => return self.report(error, true, cx),
        };
        self.sync_cut_path(cx);
        self.report("已剪切 · Finder ⌥⌘V · Explorer P / ⌘V · 仅刷新本地索引", false, cx);
        let settings = self.store.settings.clone();
        let lock = self.index_lock.clone();
        let job = self.runtime.spawn(async move {
            let (source, target) = cut.wait_for_move().await?;
            let _guard = lock.lock().await;
            Some(fs_update::update_moved(&settings, &source, target.as_deref()).await)
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = match job.await {
                Ok(None) => return,
                Ok(Some(result)) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = cx.update(|window, cx| {
                entity.update(cx, |this, cx| {
                    this.sync_cut_path(cx);
                    if matches!(this.mode, Mode::Fs) {
                        this.schedule(Duration::ZERO, window, cx);
                    }
                    if let Err(error) = result {
                        if window.is_window_active() {
                            this.report(error, true, cx);
                        } else {
                            this.pending_cut_error = Some(error);
                        }
                    }
                })
            });
        })
        .detach();
    }

    pub fn save_and_search(&mut self, window: &Window, cx: &mut Context<Self>) {
        match self.save() {
            Ok(()) => self.schedule(Duration::ZERO, window, cx),
            Err(error) => self.report(error, true, cx),
        }
    }

    pub fn open_clipboard(&mut self, action: Action, window: &Window, cx: &mut Context<Self>) {
        let settings = self.store.settings.clone();
        let job = self.runtime.spawn(async move {
            let path = actions::read_clipboard_path().await?;
            actions::open(&settings, action, &path).await
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            if let Err(error) = result {
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |this, cx| {
                        this.show(window, cx);
                        this.report(error, true, cx);
                    })
                });
            }
        })
        .detach();
    }

    fn open(&mut self, action: Action, path: String, window: &Window, cx: &mut Context<Self>) {
        if self.opening {
            return;
        }
        self.opening = true;
        if std::mem::take(&mut self.auto_copy) {
            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
            self.sync_cut_path(cx);
        }
        let settings = self.store.settings.clone();
        let mode = self.mode;
        let job = self
            .runtime
            .spawn(async move { actions::open_with_mode(&settings, action, mode, &path).await });
        cx.spawn_in(window, async move |entity, cx| {
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = cx.update(|window, cx| {
                entity.update(cx, |this, cx| {
                    this.opening = false;
                    match result {
                        Ok(()) => this.minimize(window, cx),
                        Err(error) => this.report(error, true, cx),
                    }
                })
            });
        })
        .detach();
    }

    pub fn update_index(&mut self, target: &'static str, window: &Window, cx: &mut Context<Self>) {
        if self.updating {
            return;
        }
        self.updating = true;
        self.index_status = "正在更新…".into();
        self.index_output.clear();
        let settings = self.store.settings.clone();
        let (send, mut receive) = mpsc::unbounded_channel();
        let lock = self.index_lock.clone();
        let job = self.runtime.spawn(async move {
            let _guard = lock.lock().await;
            fs_update::update(&settings, target, |line| {
                let _ = send.send(line);
            })
            .await
        });
        cx.spawn_in(window, async move |entity, cx| {
            while let Some(line) = receive.recv().await {
                if entity
                    .update(cx, |this, cx| {
                        if this.index_output.len() == 200 {
                            this.index_output.pop_front();
                        }
                        this.index_output.push_back(line);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = entity.update(cx, |this, cx| {
                this.updating = false;
                this.index_status = result.err().unwrap_or_else(|| "索引更新完成".into());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
