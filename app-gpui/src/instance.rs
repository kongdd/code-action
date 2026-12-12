//! Single-instance guard. A local loopback connection only requests showing the
//! existing window; no commands or file contents are accepted.
use fs2::FileExt;
use std::{
    fs::{self, File, OpenOptions},
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tokio::{runtime::Handle, task::JoinHandle};

pub struct Instance {
    _lock: File,
    endpoint: PathBuf,
    task: JoinHandle<()>,
}

impl Instance {
    pub fn start(
        config: &Path,
        runtime: &Handle,
        wake: impl Fn() -> bool + Send + 'static,
    ) -> io::Result<Option<Self>> {
        let directory = config.parent().ok_or_else(|| io::Error::other("无效配置目录"))?;
        fs::create_dir_all(directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("gpui-instance.lock"))?;
        let endpoint = directory.join("gpui-instance.port");

        // Retry only on a concurrent startup, never poll while idle.
        for _ in 0..30 {
            match FileExt::try_lock_exclusive(&lock) {
                Ok(()) => {
                    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
                    listener.set_nonblocking(true)?;
                    let port = listener.local_addr()?.port();
                    // Remove a stale endpoint left after a crash before publishing the new one.
                    let _ = fs::remove_file(&endpoint);
                    fs::write(&endpoint, port.to_string())?;
                    let task = runtime.spawn(async move {
                        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                            return;
                        };
                        while let Ok((_stream, _peer)) = listener.accept().await {
                            if !wake() {
                                break;
                            }
                        }
                    });
                    return Ok(Some(Self { _lock: lock, endpoint, task }));
                }
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    if let Ok(value) = fs::read_to_string(&endpoint)
                        && let Ok(port) = value.trim().parse::<u16>()
                    {
                        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                        if TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok()
                        {
                            return Ok(None);
                        }
                    }
                    thread::sleep(Duration::from_millis(80));
                }
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("Code Action 已运行，但无法唤起现有窗口"))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.task.abort();
        let _ = fs::remove_file(&self.endpoint);
        // The OS releases the file lock when the handle is dropped.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_wakes_first_and_exit_releases_guard() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let wake = move || sender.send(()).is_ok();
        let primary = Instance::start(&path, runtime.handle(), wake.clone()).unwrap().unwrap();
        assert!(Instance::start(&path, runtime.handle(), wake.clone()).unwrap().is_none());
        assert!(
            runtime
                .block_on(async {
                    tokio::time::timeout(Duration::from_secs(2), receiver.recv()).await
                })
                .unwrap()
                .is_some()
        );
        drop(primary);
        assert!(Instance::start(&path, runtime.handle(), wake).unwrap().is_some());
    }
}
