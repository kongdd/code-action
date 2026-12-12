use code_action_core::{
    actions::{self, Action},
    history,
};
use gpui::{ClipboardItem, Context};
use std::time::Duration;

use crate::launcher::Launcher;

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

impl Launcher {
    pub fn item_command(&mut self, index: usize, command: ItemCommand, cx: &mut Context<Self>) {
        use ItemCommand::*;

        let Some(item) = self.items.get(index) else { return };
        let path = item.path.clone();
        match command {
            Open(action) => self.open(action, path, cx),
            Pin => self.toggle_pin(path, cx),
            CopyPath => self.copy_path(path, cx),
            CopyLinuxPath => self.copy_path(path.replace('\\', "/"), cx),
            CopyFile => self.copy_file(path, cx),
            #[cfg(target_os = "macos")]
            CutFile => self.cut_file(path, cx),
            RemoveHistory => self.remove_history(path, cx),
        }
    }

    fn toggle_pin(&mut self, path: String, cx: &mut Context<Self>) {
        let favorites = &mut self.store.preferences.favorites;
        if let Some(index) = favorites.iter().position(|entry| *entry == path) {
            favorites.remove(index);
        } else {
            favorites.insert(0, path);
        }
        self.save_and_search(cx);
    }

    fn remove_history(&mut self, path: String, cx: &mut Context<Self>) {
        let settings = self.store.settings.clone();
        let job = self.runtime.spawn_blocking(move || {
            history::remove(&settings, &path)?;
            Ok::<_, String>(path)
        });
        cx.spawn(async move |entity, cx| {
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = entity.update(cx, |this, cx| match result {
                Ok(path) => {
                    this.store.preferences.favorites.retain(|entry| *entry != path);
                    this.save_and_search(cx);
                }
                Err(error) => this.report(error, true, cx),
            });
        })
        .detach();
    }

    fn save_and_search(&mut self, cx: &mut Context<Self>) {
        match self.save() {
            Ok(()) => self.schedule_search(Duration::ZERO, cx),
            Err(error) => self.report(error, true, cx),
        }
    }

    fn copy_path(&mut self, path: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(path));
        self.sync_cut_path(cx);
        self.report("已复制路径", false, cx);
    }

    fn copy_file(&mut self, path: String, cx: &mut Context<Self>) {
        let job = self.runtime.spawn_blocking(move || actions::copy_file(&path));
        cx.spawn(async move |entity, cx| {
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = entity.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.sync_cut_path(cx);
                    let message = if cfg!(target_os = "macos") {
                        "已复制 · Finder ⌘V"
                    } else {
                        "已复制文件"
                    };
                    this.report(message, false, cx);
                }
                Err(error) => this.report(error, true, cx),
            });
        })
        .detach();
    }

    pub(crate) fn sync_cut_path(&mut self, _cx: &mut Context<Self>) {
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
    fn cut_file(&mut self, path: String, cx: &mut Context<Self>) {
        let cut = match actions::cut_file(&path) {
            Ok(cut) => cut,
            Err(error) => return self.report(error, true, cx),
        };
        self.sync_cut_path(cx);
        self.report("已剪切 · Finder ⌥⌘V · Explorer P / ⌘V · 仅刷新本地索引", false, cx);
        self.watch_move(cut, cx);
    }

    pub fn open_clipboard(&mut self, action: Action, cx: &mut Context<Self>) {
        let settings = self.store.settings.clone();
        let job = self.runtime.spawn(async move {
            let path = actions::read_clipboard_path().await?;
            actions::open(&settings, action, &path).await
        });
        cx.spawn(async move |entity, cx| {
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            if let Err(error) = result {
                let _ = entity.update_in(cx, |this, window, cx| {
                    this.show(window, cx);
                    this.report(error, true, cx);
                });
            }
        })
        .detach();
    }

    fn open(&mut self, action: Action, path: String, cx: &mut Context<Self>) {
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
        cx.spawn(async move |entity, cx| {
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = entity.update_in(cx, |this, window, cx| {
                this.opening = false;
                match result {
                    Ok(()) => this.minimize(window, cx),
                    Err(error) => this.report(error, true, cx),
                }
            });
        })
        .detach();
    }
}
