use code_action_core::fs_update;
use gpui::Context;
use std::{collections::VecDeque, sync::Arc};
use tokio::sync::{Mutex, mpsc};

use crate::launcher::Launcher;

pub struct IndexState {
    pub updating: bool,
    pub status: String,
    pub output: VecDeque<String>,
    // Manual updates and post-move refreshes write to the same index.
    lock: Arc<Mutex<()>>,
    #[cfg(target_os = "macos")]
    pub pending_cut_error: Option<String>,
}

impl Default for IndexState {
    fn default() -> Self {
        Self {
            updating: false,
            status: "请选择更新或同步操作。".into(),
            output: VecDeque::new(),
            lock: Arc::default(),
            #[cfg(target_os = "macos")]
            pending_cut_error: None,
        }
    }
}

impl IndexState {
    fn push_line(&mut self, line: String) {
        if self.output.len() == 200 {
            self.output.pop_front();
        }
        self.output.push_back(line);
    }
}

impl Launcher {
    pub fn update_index(&mut self, target: &'static str, label: &str, cx: &mut Context<Self>) {
        if self.index.updating {
            return;
        }
        let settings = self.store.settings.clone();
        let action = if target == "local" {
            label.to_owned()
        } else {
            format!("{label}（{}）", settings.nas_host)
        };
        self.index.updating = true;
        self.index.status = format!("{action}：进行中…");
        self.index.output.clear();
        self.index.push_line(format!("[{action}]"));
        let (send, mut receive) = mpsc::unbounded_channel();
        let lock = self.index.lock.clone();
        let job = self.runtime.spawn(async move {
            let _guard = lock.lock().await;
            fs_update::update(&settings, target, |line| {
                let _ = send.send(line);
            })
            .await
        });
        cx.spawn(async move |entity, cx| {
            while let Some(line) = receive.recv().await {
                if entity
                    .update(cx, |this, cx| {
                        this.index.push_line(line);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = job.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = entity.update(cx, |this, cx| {
                this.index.updating = false;
                this.index.status = match result {
                    Ok(()) => format!("{action}：已完成。"),
                    Err(error) => format!("{action}失败：{error}"),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn watch_move(
        &self,
        cut: code_action_core::actions::CutFile,
        cx: &mut Context<Self>,
    ) {
        use code_action_core::actions::Mode;
        use std::time::Duration;

        let settings = self.store.settings.clone();
        let lock = self.index.lock.clone();
        let job = self.runtime.spawn(async move {
            let (source, target) = cut.wait_for_move().await?;
            let _guard = lock.lock().await;
            Some(fs_update::update_moved(&settings, &source, target.as_deref()).await)
        });
        cx.spawn(async move |entity, cx| {
            let result = match job.await {
                Ok(None) => return,
                Ok(Some(result)) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = entity.update_in(cx, |this, window, cx| {
                this.sync_cut_path(cx);
                if matches!(this.mode, Mode::Fs) {
                    this.schedule_search(Duration::ZERO, cx);
                }
                if let Err(error) = result {
                    if window.is_window_active() {
                        this.report(error, true, cx);
                    } else {
                        this.index.pending_cut_error = Some(error);
                    }
                }
            });
        })
        .detach();
    }
}

#[test]
fn index_output_keeps_the_last_200_lines() {
    let mut index = IndexState::default();
    for i in 0..201 {
        index.push_line(i.to_string());
    }
    assert_eq!(index.output.len(), 200);
    assert_eq!(index.output[0], "1");
    assert_eq!(index.output[199], "200");
}
