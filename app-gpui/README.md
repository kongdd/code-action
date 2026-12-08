# Code Action · GPUI 预览

独立的纯 Rust 桌面版，按 [Tauri 版](../app/README.md) 的界面布局制作。两版共用搜索核心和图标，无须 Node.js、Vite 或 WebView。

## 运行

在仓库根目录执行：

```sh
cargo run --manifest-path app-gpui/Cargo.toml
```

- macOS：安装 Xcode Command Line Tools。
- Windows：使用 Rust MSVC 工具链，安装 Visual Studio Build Tools 的「使用 C++ 的桌面开发」。
- Linux：支持 X11 和 Wayland。在 Ubuntu 上安装下列构建依赖，并确保图形驱动可用：

  ```sh
  sudo apt install build-essential pkg-config libfontconfig1-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
  ```

项目搜索读取 VS Code / Zed 历史；文件搜索仍依赖 [fs](https://github.com/kongdd/fs) 和已有索引。

## 与旧版的差异

- 首次运行读取旧版设置作为默认值，随后保存到同目录下的 `config-gpui.json`，不会覆盖 Tauri 配置。
- `↑` / `↓` 选择，`PageUp` / `PageDown` 翻页，`Enter` 打开，`Cmd/Ctrl+Enter` 置顶，`Cmd/Ctrl+1–9` 打开对应结果。`Esc` 返回搜索或收起窗口；托盘可用时，失焦和 `×` 均收起窗口而不退出。
- 托盘菜单可显示窗口、打开设置、重启或退出。全局快捷键修改立即生效，功能别名自动保存。若同时运行 Tauri 版，同一组合键不能由两版同时占用。
- Linux 托盘要求桌面环境支持 StatusNotifierItem（GNOME 通常需 AppIndicator 扩展）。Wayland 全局快捷键要求桌面环境实现 `GlobalShortcuts` portal，组合键由系统授权；若不支持，仍可使用普通窗口。
- macOS 支持剪切文件：在 Finder 中按 `⌥⌘V` 移动后，自动刷新受影响的 `fs` 索引条目。

[三平台构建与测试](../.github/workflows/build-gpui.yml) 独立于 Tauri 版。Cargo.lock 不入库；CI 临时生成后以 `--locked` 完成 GPUI 测试和 release 构建，并上传各平台可执行文件供验收。正式安装包仍由旧版 Release 工作流生成，待 GPUI 实机验收后切换。
