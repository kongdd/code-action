import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createMenuHoverGuard } from "./menu-hover";
import fileIcon from "../../assets/icons/file.svg?url";
import folderIcon from "../../assets/icons/folder.svg?url";
import remoteIcon from "../../assets/icons/remote.svg?url";
import vscodeIcon from "../../assets/icons/vscode.svg?url";
import "./style.css";

type Mode = "vscode" | "zed" | "fs";
type Action = "default" | "system" | "vscode" | "zed" | "directory" | "terminal";
interface Item { title: string; path: string; remote: boolean; vscode_history: boolean }
interface Shortcut {
  id: string;
  accelerator: string;
  action: string;
  enabled: boolean;
  autoCopy: boolean;
}
interface Settings {
  database: string;
  mergeHistory: boolean;
  fsBinary: string;
  nasHost: string;
  code: string;
  zed: string;
  terminal: string;
  directoryOpener: "system" | "dirdeck" | "explorer";
  shortcuts: Shortcut[];
  clipboardShortcutsAdded: boolean;
  aliases: Record<string, string>;
}
interface Preferences { favorites: string[]; queries: Record<string, string>; mode: string }
interface Store { settings: Settings; preferences: Preferences }

const MODES: Record<Mode, string> = {
  vscode: "vsc_action",
  zed: "zed_action",
  fs: "fs_action",
};
const ACTIONS: [string, string][] = [
  ["toggle", "显示/隐藏窗口"],
  ["vscode", "vsc_action"],
  ["zed", "zed_action"],
  ["fs", "fs_action"],
  ["clipboard-vscode", "用 VSCode 打开剪贴板路径（macOS）"],
  ["clipboard-zed", "用 Zed 打开剪贴板路径（macOS）"],
];

function element<T extends HTMLElement>(selector: string): T {
  const node = document.querySelector<T>(selector);
  if (!node) throw new Error(`Missing element: ${selector}`);
  return node;
}

element<HTMLImageElement>(".logo").src = vscodeIcon;
element<HTMLImageElement>("#empty img").src = fileIcon;

const query = element<HTMLInputElement>("#query");
const results = element<HTMLUListElement>("#results");
const notice = element("#notice");
const empty = element("#empty");
const emptyTitle = element(".empty-title");
const loading = element("#loading");
const panel = element("#search-panel");
const settingsPanel = element("#settings");
const generalForm = element<HTMLFormElement>("form.pane");
const IS_MAC = navigator.userAgent.includes("Mac");
const directoryOpener = element<HTMLSelectElement>('select[name="directoryOpener"]');
if (IS_MAC) {
  directoryOpener.options[0].textContent = "Finder";
  directoryOpener.add(new Option("DirDeck", "dirdeck"));
  directoryOpener.add(new Option("Explorer", "explorer"));
} else if (navigator.userAgent.includes("Windows")) {
  directoryOpener.options[0].textContent = "资源管理器";
}

const menu = element("#context-menu");
const menuHover = createMenuHoverGuard();
document.addEventListener("mousemove", (event) => menuHover.track(event), true);
document.addEventListener("mousedown", (event) => menuHover.track(event), true);

function closeMenu() {
  if (menu.hidden) return;
  menuHover.close();
  menu.hidden = true;
}

const modeToggle = element<HTMLButtonElement>("#mode-toggle");
const modeMenu = element<HTMLUListElement>("#mode-menu");
const shortcutRows = element("#shortcut-rows");
const aliasRows = element("#alias-rows");
let store: Store;
let mode: Mode = "vscode";
let items: Item[] = [];
let selected = 0;
let epoch = 0;
let timer: ReturnType<typeof setTimeout>;
let saveQueue = Promise.resolve();
let opening = false;
let recording: { id: string; element: HTMLElement } | null = null;
let autoCopyNext = false;
let cutPath: string | null = null;
let cutSync = 0;
let saveTimer: ReturnType<typeof setTimeout>;
let noticeTimer: ReturnType<typeof setTimeout>;
let keepNotice = false;
let pendingCutError: string | null = null;

function report(message: unknown, success = false, keep = false) {
  keepNotice = keep;
  notice.textContent = String(message);
  notice.dataset.kind = success ? "success" : "error";
  notice.hidden = false;
  // 提示自动退场，避免长期占据顶部。
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => { notice.hidden = true; }, success ? 3000 : 8000);
}

function showCutError() {
  if (!pendingCutError || !document.hasFocus()) return;
  report(pendingCutError, false, true);
  pendingCutError = null;
}

async function syncCutPath() {
  if (!IS_MAC) return;
  const request = ++cutSync;
  const path = await invoke<string | null>("clipboard_cut_path");
  if (request !== cutSync || path === cutPath) return;
  cutPath = path;
  items.forEach((item, index) => {
    results.children[index]?.classList.toggle("cut", !item.remote && item.path === cutPath);
  });
}

function persist(): Promise<void> {
  const preferences = structuredClone(store.preferences);
  // 串行写入，避免慢的旧请求覆盖最新的关键字与收藏。
  saveQueue = saveQueue.catch(() => {}).then(() => invoke("save_preferences", { preferences }));
  return saveQueue;
}

function remember() {
  store.preferences.queries[mode] = query.value;
  store.preferences.mode = mode;
  // 防抖写盘：连续键入不必每次都落盘。
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => void persist().catch(report), 400);
}

/// 隐藏前把未落盘的查询刷到磁盘，然后收起窗口。
function dismiss() {
  clearTimeout(saveTimer);
  autoCopyNext = false;
  void persist().catch(report);
  void invoke("hide_window").catch(report);
}

function active(scroll = false) {
  for (const [i, node] of [...results.children].entries()) {
    const current = i === selected;
    node.setAttribute("aria-selected", String(current));
    const hint = node.querySelector(".shortcut");
    // 右侧提示只标注当前行与可用数字键，避免每行都塞入键位。
    if (hint) hint.textContent = current ? "↵" : i < 9 ? "⌘" + (i + 1) : "";
  }
  const node = results.children[selected];
  if (node) {
    query.setAttribute("aria-activedescendant", node.id);
    if (scroll) node.scrollIntoView({ block: "nearest" });
  } else {
    query.removeAttribute("aria-activedescendant");
  }
}

// 桌面版与 uTools 共用仓库根目录的图标，Vite 负责打包资源。
const ICONS = import.meta.glob<string>("../../assets/icons/*.svg", { eager: true, query: "?url", import: "default" });

function iconFor(item: Item): string {
  if (item.remote) return remoteIcon;
  const name = item.path.split("/").pop() || "";
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  if (!ext) return folderIcon;
  return ICONS[`../../assets/icons/${ext}.svg`] || fileIcon;
}

/// fs 模式下把查询词还原为可高亮的片段，去掉 path: 等前缀与通配符。
function terms(): string[] {
  if (mode !== "fs") return [];
  return query.value
    .split(/\s+/)
    .map((word) => word.replace(/^(path|name|ext):/i, "").replaceAll("*", ""))
    .filter((word) => word.length > 1);
}

/// 用 mark 包裹命中片段，其余保持纯文本节点。
function fill(node: HTMLElement, text: string, words: string[]) {
  node.replaceChildren();
  if (!words.length) { node.textContent = text; return; }
  const lower = text.toLowerCase();
  const hits: [number, number][] = [];
  for (const word of words) {
    const target = word.toLowerCase();
    for (let at = lower.indexOf(target); at >= 0; at = lower.indexOf(target, at + target.length)) {
      hits.push([at, at + target.length]);
    }
  }
  hits.sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const hit of hits) {
    const last = merged.at(-1);
    if (last && hit[0] <= last[1]) last[1] = Math.max(last[1], hit[1]);
    else merged.push([...hit]);
  }
  let cursor = 0;
  for (const [start, end] of merged) {
    if (start > cursor) node.append(text.slice(cursor, start));
    const mark = document.createElement("mark");
    mark.textContent = text.slice(start, end);
    node.append(mark);
    cursor = end;
  }
  if (cursor < text.length) node.append(text.slice(cursor));
}

function displayPath(value: string, remote: boolean): string {
  if (!remote) return value;
  try { return decodeURIComponent(value); } catch { return value; }
}

function render() {
  results.replaceChildren();
  const words = terms();
  items.forEach((item, index) => {
    const row = document.createElement("li");
    row.id = `result-${index}`;
    row.role = "option";
    row.classList.toggle("cut", !item.remote && item.path === cutPath);
    const icon = document.createElement("img");
    icon.src = iconFor(item);
    icon.alt = "";
    const text = document.createElement("div");
    text.className = "text";
    const title = document.createElement("strong");
    const pinned = store.preferences.favorites.includes(item.path);
    fill(title, (pinned ? "★ " : "") + displayPath(item.title, item.remote), words);
    const path = document.createElement("span");
    fill(path, displayPath(item.path, item.remote), words);
    text.append(title, path);
    row.append(icon, text);
    const shortcut = document.createElement("span");
    shortcut.className = "shortcut";
    row.append(shortcut);
    // 菜单收起后，鼠标实际移动前不改变选中行。
    row.addEventListener("mousemove", () => {
      if (!menu.hidden || menuHover.blocked) return;
      selected = index;
      active();
    });
    row.addEventListener("click", () => void open(item));
    row.addEventListener("contextmenu", (event) => context(event, item));
    results.append(row);
  });
  active();
}

function schedule(delay = 180) {
  clearTimeout(timer);
  const request = ++epoch;
  items = [];
  selected = 0;
  closeMenu();
  render();
  empty.hidden = true;
  if (!keepNotice) notice.hidden = true;
  loading.hidden = false;
  timer = setTimeout(() => void search(request), delay);
}

async function search(request: number) {
  try {
    const found = await invoke<Item[]>("search", { mode, query: query.value });
    if (request !== epoch) return;
    items = found;
    selected = 0;
    loading.hidden = true;
    render();
    empty.hidden = items.length > 0;
    emptyTitle.textContent = mode === "fs" && !query.value.trim()
      ? "输入关键词搜索全部文件索引" : "没有匹配结果";
  } catch (error) {
    if (request !== epoch) return;
    items = [];
    loading.hidden = true;
    render();
    empty.hidden = true;
    report(error);
  }
}

function setMode(next: Mode) {
  mode = next;
  store.preferences.mode = mode;
  modeToggle.textContent = store.settings.aliases[mode] || MODES[mode];
  for (const option of modeMenu.querySelectorAll<HTMLElement>("li[data-mode]")) {
    option.setAttribute("aria-selected", String(option.dataset.mode === mode));
  }
  query.value = store.preferences.queries[mode] || "";
  query.placeholder = mode === "fs"
    ? "搜索全部索引，例如 *.pdf、soil rain、path:papers Kong" : "搜索最近打开的项目";
  void persist().catch(report);
  schedule(0);
  query.focus();
}

function toggleModes(show?: boolean) {
  const open = show ?? modeMenu.hidden;
  modeMenu.hidden = !open;
  modeToggle.setAttribute("aria-expanded", String(open));
}

async function pin(item: Item) {
  const favorites = store.preferences.favorites;
  store.preferences.favorites = favorites.includes(item.path)
    ? favorites.filter((path) => path !== item.path) : [item.path, ...favorites];
  try {
    await persist();
    schedule(0);
  } catch (error) { report(error); }
}

async function removeHistory(item: Item) {
  try {
    await invoke("remove_history", { path: item.path });
    store.preferences.favorites = store.preferences.favorites.filter((path) => path !== item.path);
    await persist();
    schedule(0);
  } catch (error) { report(error); }
}

async function open(item: Item | undefined, action: Action = "default") {
  if (!item || opening) return;
  opening = true;
  closeMenu();
  try {
    // 快捷键勾选“自动复制”时，打开前先复制路径。
    if (autoCopyNext) {
      autoCopyNext = false;
      await invoke("copy_text", { text: item.path }).catch(report);
    }
    await invoke("open_item", { action, mode, path: item.path });
    autoCopyNext = false;
    await invoke("hide_window");
  } catch (error) { report(error); }
  finally { opening = false; }
}

function context(event: MouseEvent, item: Item) {
  event.preventDefault();
  // 右键同时选中该行，操作对象与高亮保持一致。
  selected = items.indexOf(item);
  active();
  menu.replaceChildren();
  const actions: [string, () => void][] = [];
  if (!item.remote) actions.push(["用默认软件打开", () => void open(item, "system")]);
  if (!item.path.startsWith("ssh://")) actions.push(["用 VSCode 打开", () => void open(item, "vscode")]);
  if (!item.remote || item.path.startsWith("ssh://") || item.path.startsWith("vscode-remote://ssh-remote+")) {
    actions.push(["用 Zed 打开", () => void open(item, "zed")]);
  }
  if (!item.remote) actions.push(
    ["打开所在目录", () => void open(item, "directory")],
    ["在终端打开", () => void open(item, "terminal")],
  );
  actions.push([store.preferences.favorites.includes(item.path) ? "取消置顶" : "置顶", () => void pin(item)]);
  if (!item.remote) {
    actions.push(["复制文件", () => {
      void invoke("copy_file", { path: item.path })
        .then(syncCutPath)
        .then(() => report(IS_MAC ? "已复制 · Finder ⌘V" : "已复制文件", true))
        .catch(report);
    }]);
    if (IS_MAC) actions.push(["剪切文件（Finder 中按 ⌥⌘V）", () => {
      void invoke("cut_file", { path: item.path })
        .then(async () => {
          await syncCutPath();
          report("已剪切 · Finder ⌥⌘V · Explorer P / ⌘V · 仅刷新本地索引", true);
        })
        .catch(report);
    }]);
  }
  actions.push(
    ["复制路径", () => { void invoke("copy_text", { text: item.path }).then(syncCutPath).catch(report); }],
    ["复制 Linux 路径", () => { void invoke("copy_text", { text: item.path.replaceAll("\\", "/") }).then(syncCutPath).catch(report); }],
  );
  if (mode !== "fs" && item.vscode_history) actions.push(["从 VSCode 历史记录移除", () => void removeHistory(item)]);
  for (const [label, action] of actions) {
    const button = document.createElement("button");
    button.type = "button";
    button.role = "menuitem";
    button.textContent = label;
    button.addEventListener("click", () => { closeMenu(); action(); });
    menu.append(button);
  }
  menu.hidden = false;
  menu.querySelector("button")?.focus();
  menu.style.left = `${Math.max(0, Math.min(event.clientX, innerWidth - menu.offsetWidth - 8))}px`;
  menu.style.top = `${Math.max(0, Math.min(event.clientY, innerHeight - menu.offsetHeight - 8))}px`;
}

/* ---------- 快捷键设置 ---------- */

// 组合键文本与 global-hotkey 解析格式一致：macOS 的 ⌘ 记为 Command，其他平台的 Win 键记为 Super。
const MODIFIER_LABELS: [string, string][] = [
  ["Meta", IS_MAC ? "Command" : "Super"],
  ["Control", "Control"],
  ["Alt", "Alt"],
  ["Shift", "Shift"],
];

function acceleratorOf(event: KeyboardEvent): string | null {
  if (["Meta", "Control", "Alt", "Shift"].includes(event.key)) return null;
  const parts = MODIFIER_LABELS
    .filter(([id]) => event.getModifierState(id))
    .map(([, label]) => label);
  // 使用物理键码，避免空格、Option 字符和非英文输入法导致录制失败。
  const key = event.code.replace(/^(Key|Digit)/, "");
  if (!/^[A-Z0-9]$/.test(key) && !["Space", "Enter", "Tab", "Escape", "Backspace", "Delete",
    "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "PageUp", "PageDown",
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"].includes(key)) {
    return null;
  }
  // 无修饰键的组合容易被系统占用，直接忽略。
  if (!parts.length) return null;
  return [...parts, key].join("+");
}

function shortcutRow(shortcut: Shortcut): HTMLElement {
  const row = document.createElement("div");
  row.className = "row";

  const key = document.createElement("button");
  key.type = "button";
  key.className = "key";
  key.textContent = shortcut.accelerator || "点击录制";
  key.title = "点击后按下组合键";
  key.addEventListener("click", () => {
    recording = { id: shortcut.id, element: key };
    key.classList.add("recording");
    key.textContent = "请按下组合键…";
  });

  const select = document.createElement("select");
  for (const [value, label] of ACTIONS) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = label;
    option.selected = shortcut.action === value;
    select.append(option);
  }
  select.addEventListener("change", () => {
    shortcut.action = select.value;
    void saveShortcuts();
  });

  const toggle = document.createElement("label");
  toggle.className = "switch";
  toggle.title = "启用/禁用此全局快捷键";
  const checkbox = document.createElement("input");
  checkbox.type = "checkbox";
  checkbox.setAttribute("aria-label", "启用此全局快捷键");
  checkbox.checked = shortcut.enabled;
  checkbox.addEventListener("change", () => {
    shortcut.enabled = checkbox.checked;
    void saveShortcuts();
  });
  const track = document.createElement("span");
  toggle.append(checkbox, track);

  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "remove";
  remove.textContent = "🗑";
  remove.title = "删除";
  remove.addEventListener("click", () => {
    store.settings.shortcuts = store.settings.shortcuts.filter((item) => item.id !== shortcut.id);
    renderShortcuts();
    void saveShortcuts();
  });

  row.append(key, select, toggle, remove);
  return row;
}

function renderShortcuts() {
  shortcutRows.replaceChildren(...store.settings.shortcuts.map(shortcutRow));
}

function renderAliases() {
  aliasRows.replaceChildren(...(Object.keys(MODES) as Mode[]).map((key) => {
    const row = document.createElement("div");
    row.className = "row alias";
    const label = document.createElement("span");
    label.className = "alias-name";
    label.textContent = MODES[key];
    const input = document.createElement("input");
    input.type = "text";
    input.placeholder = "留空使用默认名称";
    input.value = store.settings.aliases[key] || "";
    input.addEventListener("change", () => {
      const aliases = { ...store.settings.aliases };
      if (input.value.trim()) aliases[key] = input.value.trim();
      else delete aliases[key];
      store.settings.aliases = aliases;
      modeToggle.textContent = aliases[mode] || MODES[mode];
      void saveSettings();
    });
    row.append(label, input);
    return row;
  }));
}

// 别名随基础设置一起保存。
async function saveSettings() {
  try {
    await invoke("save_settings", { settings: store.settings });
  } catch (error) { report(error); }
}

async function saveShortcuts() {
  try {
    await invoke("save_shortcuts", { shortcuts: store.settings.shortcuts });
  } catch (error) {
    report(error);
    await invoke<Store>("load_store").then((saved) => {
      store.settings.shortcuts = saved.settings.shortcuts;
      renderShortcuts();
    }).catch(report);
  }
}

function settings(visible: boolean) {
  settingsPanel.hidden = !visible;
  panel.hidden = visible;
  closeMenu();
  toggleModes(false);
  clearTimeout(timer);
  ++epoch;
  if (visible) {
    const host = store.settings.nasHost;
    element("#fs-host-hint").textContent = `NAS 主机：${host}。首次使用前请执行 fs machine add ${host}。`;
    for (const [name, value] of Object.entries(store.settings)) {
      if (name === "shortcuts" || name === "aliases") continue;
      const field = generalForm.elements.namedItem(name) as HTMLInputElement | HTMLSelectElement;
      if (!field) continue;
      if (field instanceof HTMLInputElement && field.type === "checkbox") {
        field.checked = Boolean(value);
      } else {
        field.value = name === "directoryOpener" && !IS_MAC ? "system" : String(value);
      }
    }
    renderShortcuts();
    renderAliases();
  } else {
    query.focus();
    schedule(0);
  }
}

query.addEventListener("input", () => { remember(); schedule(); });
modeToggle.addEventListener("click", (event) => { event.stopPropagation(); toggleModes(); });
for (const option of modeMenu.querySelectorAll<HTMLElement>("li[data-mode]")) {
  option.addEventListener("click", () => {
    toggleModes(false);
    setMode(option.dataset.mode as Mode);
  });
}
element("#settings-toggle").addEventListener("click", () => settings(settingsPanel.hidden));
element("#settings-cancel").addEventListener("click", () => settings(false));
element("#hide").addEventListener("click", dismiss);
element("#shortcut-add").addEventListener("click", () => {
  store.settings.shortcuts.push({
    id: `custom-${Date.now()}`,
    accelerator: "",
    action: "fs",
    enabled: true,
    autoCopy: false,
  });
  renderShortcuts();
  void saveShortcuts();
});

for (const tab of document.querySelectorAll<HTMLElement>(".tab[data-tab]")) {
  tab.addEventListener("click", () => {
    for (const other of document.querySelectorAll<HTMLElement>(".tab[data-tab]")) {
      other.setAttribute("aria-selected", String(other === tab));
    }
    for (const pane of document.querySelectorAll<HTMLElement>(".pane[data-pane]")) {
      pane.hidden = pane.dataset.pane !== tab.dataset.tab;
    }
  });
}

const fsUpdateButtons = [...document.querySelectorAll<HTMLButtonElement>("[data-fs-target]")];
const fsUpdateOutput = element("#fs-update-output");
const fsUpdateStatus = element("#fs-update-status");
let fsUpdating = false;

for (const button of fsUpdateButtons) {
  button.addEventListener("click", async () => {
    if (fsUpdating) return;
    const target = button.dataset.fsTarget;
    const action = target === "local" ? button.textContent : `${button.textContent}（${store.settings.nasHost}）`;
    fsUpdating = true;
    fsUpdateButtons.forEach((item) => { item.disabled = true; });
    fsUpdateOutput.textContent = `[${action}]\n`;
    fsUpdateStatus.textContent = `${action}：进行中…`;
    let unlisten: (() => void) | undefined;
    try {
      unlisten = await listen<string>("fs-update-output", (event) => {
        fsUpdateOutput.textContent += event.payload;
        fsUpdateOutput.scrollTop = fsUpdateOutput.scrollHeight;
      });
      await invoke("update_fs_database", { target });
      fsUpdateStatus.textContent = `${action}：已完成。`;
    } catch (error) {
      fsUpdateStatus.textContent = `${action}失败：${String(error)}`;
    } finally {
      unlisten?.();
      fsUpdating = false;
      fsUpdateButtons.forEach((item) => { item.disabled = false; });
    }
  });
}

generalForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const updated = {
    ...store.settings,
    ...Object.fromEntries(
      [...new FormData(generalForm)].map(([name, value]) => [name, String(value).trim()]),
    ),
    mergeHistory: (generalForm.elements.namedItem("mergeHistory") as HTMLInputElement).checked,
  };
  try {
    await invoke("save_settings", { settings: updated });
    store.settings = updated;
    settings(false);
  } catch (error) { report(error); }
});

document.addEventListener("click", (event) => {
  if (!menu.contains(event.target as Node)) closeMenu();
  if (!modeMenu.contains(event.target as Node)) toggleModes(false);
});
document.addEventListener("keydown", (event) => {
  if (recording) {
    // 录制期间独占键盘输入，Esc 取消。
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") {
      recording = null;
      renderShortcuts();
      return;
    }
    const accelerator = acceleratorOf(event);
    if (!accelerator) return;
    const shortcut = store.settings.shortcuts.find((item) => item.id === recording!.id);
    recording = null;
    if (shortcut) {
      shortcut.accelerator = accelerator;
      renderShortcuts();
      void saveShortcuts();
    }
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    if (!menu.hidden) { closeMenu(); query.focus(); }
    else if (!modeMenu.hidden) { toggleModes(false); query.focus(); }
    else if (settingsPanel.hidden) dismiss();
    else settings(false);
    return;
  }
  if (!menu.hidden) {
    // 右键菜单内用上下键切换、回车执行。
    const buttons = [...menu.querySelectorAll("button")];
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      buttons[(current + step + buttons.length) % buttons.length]?.focus();
    }
    return;
  }
  if (!settingsPanel.hidden || !store) return;
  if ((event.ctrlKey || event.metaKey) && /^[1-9]$/.test(event.key)) {
    // 与 uTools 一致：⌘/Ctrl + 数字直接打开对应结果。
    event.preventDefault();
    const item = items[Number(event.key) - 1];
    if (item) void open(item);
  } else if (["ArrowDown", "ArrowUp", "PageDown", "PageUp"].includes(event.key)) {
    event.preventDefault();
    const direction = event.key.endsWith("Down") ? 1 : -1;
    const step = event.key.startsWith("Page") ? 10 : 1;
    selected = Math.max(0, Math.min(items.length - 1, selected + direction * step));
    active(true);
  } else if (event.key === "Enter" && items[selected]) {
    event.preventDefault();
    if (event.ctrlKey || event.metaKey) void pin(items[selected]);
    else void open(items[selected]);
  }
});

window.addEventListener("focus", () => {
  void syncCutPath().catch(report);
  showCutError();
});

async function init() {
  store = await invoke<Store>("load_store");
  await syncCutPath();
  await listen<{ mode: string; autoCopy: boolean }>("shortcut-triggered", (event) => {
    const next = event.payload.mode as Mode;
    if (!settingsPanel.hidden) settings(false);
    autoCopyNext = event.payload.autoCopy;
    if (next in MODES) setMode(next);
    query.focus();
    query.select();
  });
  await listen<string>("clipboard-error", (event) => report(event.payload));
  await listen<string | null>("fs-cut-update", (event) => {
    void syncCutPath().catch(report);
    if (mode === "fs" && settingsPanel.hidden && document.hasFocus()) schedule(0);
    if (event.payload) pendingCutError = event.payload;
    showCutError();
  });
  await listen("open-settings", () => settings(true));
  await listen("launcher-show", () => {
    void syncCutPath().catch(report);
    if (settingsPanel.hidden) {
      query.focus();
      query.select();
      schedule(0);
    }
  });
  const saved = store.preferences.mode;
  setMode(saved === "fs" || saved === "zed" ? saved : "vscode");
}

void init().catch(report);
