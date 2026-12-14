# WinRust 桌面生产力套件深度整合总设计文档

> **状态**：已对齐确认（Architecture Baseline v1.0）
> **适用范围**：WinRust 全量 Phase 0–3 架构底座、共享契约、跨模块 IPC 与功能域详细设计（预留 Phase 4 备份同步/诊断扩展点）
> **参考灵感**：[Tools3000](https://github.com/yuan278501381/Tools3000) 的桌面效率工作流与交互范式

> [!CAUTION]
> **开源协议合规红线（Clean-Room 铁律）**
> 1. Tools3000 采用 **GPL-3.0** 协议，而 WinRust 为 **MIT OR Apache-2.0** 双协议。**严禁直接复制、翻译或移植 Tools3000 的任何源码文件。** 所有能力均按本文档架构与公开 Win32 / WinRT / Rust 技术方案洁净室独立实现。
> 2. **第三方依赖协议门禁**：任何新增 Rust crate 必须为宽松协议（`MIT` / `Apache-2.0` / `BSD` / `Zlib` / `ISC`）。**明确禁用 `Slint`**（其开源形态为 GPLv3，免费桌面协议为非 OSI 专有协议），复杂可视化编辑器统一采用 **`egui`（`MIT OR Apache-2.0`）**。

---

## 1. 已锁定的核心架构决策（ADR 汇总）

| # | 决策项 | 最终拍板方案 | 核心动因 |
| :-: | :--- | :--- | :--- |
| **D1** | **设计范围** | 全量总设计（Phase 0 底座 + Phase 1–3 全功能域 + Phase 4 预留） | 统一模块边界、配置 Schema 与 IPC 契约，支持后续分期与多轨并行开发 |
| **D2** | **进程拓扑** | **按生命周期分层（+0 新增常驻进程，+1 按需短命 exe）** | 监听归现有 3 常驻宿主（`topbar`/`rs-launcher`/`ReShell`），重 UI 按需启动退出即 0 RAM |
| **D3** | **渲染与依赖** | **性能/体验/稳定性优先**；不引入 WebView2/Electron；允许局部引入宽松协议 Rust GUI | 瞬开/常驻浮层走纯 Win32 + Direct2D；复杂配置编辑器走 `egui`（退出即 0 内存/显存） |
| **D4** | **脚本生态** | **统一收口到现有 Rhai Mod 引擎**（[mods_rt.rs](../../plugins/rust-search/src/mods_rt.rs)），不引入 Lua | 避免两套脚本语言分裂，手势/快捷键/文本扩展/搜索命令共享同一套安全沙盒 |
| **D5** | **配置与热键** | 统一 `%LOCALAPPDATA%\WinRust\config.json` + 热广播 + 冲突检测 + 双轨热键 | 解决 Express 模式下与 Explorer 热键冲突，修复 `Ctrl+Alt+T` 既有撞车，关闭模块即 0 钩子 |
| **D6** | **剪贴板历史** | 原子二进制索引 + PNG/RTF/HTML/文件/色块 + 默认上限 + 可选 DPAPI 加密 + 原生 D2D 瞬开浮窗 | `<20ms` 呼出、重启不丢、兼顾隐私与低内存 |
| **D7** | **截屏/贴图/OCR** | 独立按需 `rust-capture.exe`（D2D 120Hz）+ 双层 OCR（WinRT 开箱 + 按需下载离线 ONNX 模型）+ Phase 3 长截图 & 默认关闭的 BYOK/Ollama 翻译 | 贴图/标注异常不拖累任务栏，兼顾开箱零下载与混排代码高精度识别 |
| **D8** | **搜索与文本扩展** | MFT 预过滤 + 按需多线程 SIMD `content:` 扫描 + 3 档内存策略（默认均衡）+ `bm:` 离线书签 + 拼音 + Opt-in `rs --mcp`（硬安全黑名单）+ 声明式/Rhai 双层文本扩展 | 零后台全文倒排索引开销，安全赋能本地 AI IDE |
| **D9** | **文件工作流** | `photoview` 升级 D2D + 现代格式（WebP/AVIF/SVG/动图/PSD/RAW）+ `--quicklook`（含 Media Foundation 播放，支持原生 Explorer）；File Locksmith 走 `common`（Restart Manager + 按需提权）；`ReShell` 挂载 `#32770` 对话框 `Ctrl+G` 助手 | Express 用户无需装 `rust-explorer` 也能全链路用 QuickLook 与文件解锁 |
| **D10** | **窗口与输入** | `topbar` 升级可搜 `Alt+Tab`/`Alt+\`` + SnapZones + Workspaces + 置顶/焦点框/透明度；`ReShell` 默认开启远程桌面穿透/防卡键，鼠标手势与键位重映射默认关闭（0 钩子） | 覆盖 PowerToys + AltTab + WGestures 高频体验且不影响游戏/CAD/远程桌面 |
| **D11** | **横切规范** | 全量接入 `t!/tf!` 多语言（`zh`/`en`/`ru` 必全）；全量可逆注册/卸载；`config.json` 预留 `schema_version` 与加密同步/脱敏诊断接口 | 守住 WinRust“一键彻底还原”与国际化基因 |

---

## 2. 系统总体拓扑与进程生命周期

```mermaid
flowchart TB
    subgraph Resident["常驻宿主层（零新增常驻进程 · 关闭模块即 0 钩子 / 0 RAM）"]
        Topbar["topbar.exe\n任务栏 · 剪贴板监听&D2D浮窗\nAlt+Tab/Alt+` · SnapZones · Workspaces"]
        SearchSvc["rs.exe (SYSTEM/按需休眠)\nNTFS MFT/USN · 3档内存\nSIMD content: 扫描 · MCP 后端"]
        Launcher["rs-launcher.exe\nAlt+Space/Win+R · bm:书签 · 拼音\n文本扩展器(mods_rt) · Rhai Mod 运行时"]
        ReShell["reshell.exe\n全局热键 · 远程桌面穿透&防卡键\n#32770 对话框助手 · Explorer Space QuickLook\n可选: 鼠标手势 / 键盘重映射"]
    end

    subgraph OnDemand["按需短命进程层（触发启动 · 关闭即退出 0 RAM）"]
        Capture["rust-capture.exe (新增 payload)\nF1 截屏/智能吸附/放大镜/矢量标注\nF3 120Hz 置顶贴图(冷压缩) · WinRT/ONNX OCR\nPhase3: 滚动长截图 · 可选 BYOK/Ollama 翻译"]
        PhotoQL["photoview.exe (升级复用)\nD2D 现代看图(WebP/AVIF/SVG/动图/RAW)\n--quicklook 单实例 IPC 预览(PDF/代码/ZIP/音视频)"]
        TaskMgr["rtaskmgr-win32.exe (复用)\n任务管理器 · --unlock <path> File Locksmith"]
        Settings["rust-settings.exe (升级 + egui 编辑器)\n统一模块总开关 · 热键冲突检测\nSnapZones 1:1画布 · Workspaces · 文本/手势/键位规则"]
        Explorer["rust-explorer.exe (升级)\n多标签文件管理 · Space QuickLook\n右键 File Locksmith · 标签页路径暴露给对话框助手"]
    end

    subgraph Shared["common/ (winrust-common 静态共享核心)"]
        Cfg["config.rs\nconfig.json 单一事实源\n热广播 · 热键仲裁 · schema_version"]
        Store["store.rs\n原子二进制存储 · CRC校验 · 可选DPAPI"]
        Lock["locksmith.rs\nRestart Manager + 按需提权句柄查询"]
        Zip["zipx.rs (从 rust-explorer 抽取)\nZIP/7z 列表与流式解压(OOXML/QuickLook)"]
        UI["style.rs / i18n (t!/tf!) / redact.rs"]
    end

    Resident --> Shared
    OnDemand --> Shared
    Topbar -->|"热键/右键触发"| Capture
    ReShell -->|"F1/F3 触发"| Capture
    Launcher <-->|"Named Pipe"| SearchSvc
    ReShell -->|"Ctrl+G 查目录"| SearchSvc
    ReShell -->|"Space / IPC"| PhotoQL
    Explorer -->|"Space / IPC"| PhotoQL
    Launcher -->|"Space / IPC"| PhotoQL
    Explorer -->|"--unlock"| TaskMgr
    Settings -->|"WM_WINRUST_CONFIG_CHANGED"| Resident
```

### 2.1 `payload.txt` 变更规划
在现有 13 个内嵌 `.exe` 基础上，**仅新增 1 个按需二进制**：
```text
rust-capture.exe = target/release/rust-capture.exe
```
- **常驻进程数变化**：`+0`
- **安装器 Express / Custom 行为**：
  - `rust-capture.exe` 随 `topbar`（以及可选独立项）一同部署到安装目录，未触发时不运行；
  - `photoview.exe` 与 `rtaskmgr-win32.exe` 本来就在 Express 默认安装清单中，因此 Express 用户（未替换 Explorer）同样拥有完整的 **剪贴板历史、截屏贴图 OCR、Space QuickLook、File Locksmith、搜索增强、窗口与输入效率工具**。

---

## 3. 共享底座契约（`common/` · Phase 0 必须先行）

所有后续并行开发模块均强依赖 `winrust-common` 中新增的 5 个标准模块，Phase 0 先行锁定接口后，Phase 1–3 各模块即可零冲突并行开发。

### 3.1 统一配置中心（`common/src/config.rs`）
- **文件路径**：`%LOCALAPPDATA%\WinRust\config.json`（兼容读取旧版 `%ProgramData%\WinRust\lang.txt` 与 `style.txt`，单向平滑迁移，不破坏旧安装器逻辑）。
- **写入原子性**：写同目录 `.tmp` → `FlushFileBuffers` → 备份 `.bak` → `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`。
- **热生效广播**：配置保存后通过 `RegisterWindowMessageW("WINRUST_CONFIG_CHANGED")` 向顶层窗口广播 `PostMessageW(HWND_BROADCAST, msg, section_mask, revision)`，各常驻进程在 1 秒内增量重载对应模块（关闭某功能立即调用 `UnhookWindowsHookEx` / `UnregisterHotKey` 释放资源）。
- **核心 Schema（v1）**：
```json
{
  "schema_version": 1,
  "hotkeys": {
    "takeover_win_v_in_express": false,
    "takeover_win_shift_s_in_express": false,
    "clipboard_open": "Alt+V",
    "capture_region": "F1",
    "capture_repeat": "Shift+F1",
    "pin_clipboard": "F3",
    "search_open": "Alt+Space",
    "same_app_switch": "Alt+`",
    "tile_windows": "Ctrl+Alt+T",
    "taskmgr_restore": "Ctrl+Shift+Alt+T",
    "dialog_jump": "Ctrl+G",
    "remote_unstuck": "Ctrl+Alt+Backspace"
  },
  "clipboard": {
    "enabled": true,
    "max_items": 1000,
    "max_blob_mb": 200,
    "retention_days": 30,
    "dpapi_encrypt": false,
    "excluded_processes": ["keepass.exe", "keepassxc.exe", "1password.exe", "bitwarden.exe"]
  },
  "capture": {
    "enabled": true,
    "auto_copy": true,
    "auto_save": false,
    "save_dir": "",
    "pin_cold_compress_sec": 30,
    "ocr_backend": "winrt",
    "ocr_model_dir": "",
    "translate": { "enabled": false, "provider": "ollama", "endpoint": "", "model": "" }
  },
  "search": {
    "memory_tier": "balanced",
    "idle_trim_sec": 120,
    "idle_sleep_sec": 300,
    "enable_bookmarks": true,
    "enable_pinyin": true,
    "content_max_file_mb": 16,
    "mcp_enabled": false,
    "mcp_deny_globs": ["**/.ssh/**", "**/.env*", "**/.aws/**", "**/.gnupg/**", "**/Login Data*"]
  },
  "text_expander": {
    "enabled": false,
    "pause_in_password_managers": true,
    "cjk_width_compat": true,
    "snippets": []
  },
  "quicklook": {
    "enabled": true,
    "hook_native_explorer": true,
    "autoplay_media": true
  },
  "file_locksmith": {
    "enabled": true,
    "register_explorer_context_menu": true
  },
  "dialog_assistant": {
    "enabled": true
  },
  "window_kit": {
    "enhanced_alt_tab": true,
    "same_app_alt_tilde": true,
    "snap_zones_enabled": true,
    "snap_trigger_modifier": "Shift",
    "workspaces_enabled": true,
    "focus_border_enabled": false,
    "layouts": [],
    "workspaces": []
  },
  "input": {
    "remote_desktop_guard": true,
    "remote_processes": ["mstsc.exe", "rustdesk.exe", "todesk.exe", "parsecd.exe", "moonlight.exe"],
    "mouse_gestures_enabled": false,
    "gesture_bypass_processes": ["blender.exe", "acad.exe", "sldworks.exe", "photoshop.exe", "maya.exe"],
    "keyboard_remapper_enabled": false
  },
  "backup": {
    "provider": "none",
    "encrypted": true
  }
}
```
> **既有冲突修复**：原 `topbar` 平铺窗口与 `rtaskmgr-win32` 呼出托盘均硬编码了 `Ctrl+Alt+T`。统一纳入 `hotkeys` 后，默认将 `taskmgr_restore` 调整为 `Ctrl+Shift+Alt+T`（保留 `Ctrl+Shift+Esc` 主入口），并在 `rust-settings` 热键录制器里做全局唯一性校验与冲突高亮。

### 3.2 跨进程 IPC 与 CLI 协议总表

| 调用方 → 目标方 | 传输方式 | 协议/参数契约 | 说明 |
| :--- | :--- | :--- | :--- |
| `topbar` / `ReShell` → `rust-capture.exe` | CLI 启动 + 单实例 Named Pipe (`\\.\pipe\WinRust.Capture.<sid>`) | `--region`, `--repeat`, `--window`, `--pin-clipboard`, `--ocr-file <path>`, `--scroll` | 若已有 `rust-capture`（如存在贴图）在运行，新命令通过管道秒送现有实例，避免多进程重复初始化 D2D |
| `rust-explorer` / `rs-launcher` / `ReShell` → `photoview.exe` | CLI 启动 + 单实例 Named Pipe (`\\.\pipe\WinRust.QuickLook.<sid>`) | `--quicklook <path>`, 管道指令 `SWITCH <path>` / `TOGGLE <path>` / `CLOSE` | 列表方向键移动时通过管道 `<5ms` 切换预览目标，避免反复拉起进程闪烁 |
| `rust-explorer` / Explorer 右键 → `rtaskmgr-win32.exe` | CLI 启动 | `--unlock <path>`（支持传多个路径） | 打开无常驻 File Locksmith 弹窗，关闭弹窗即退出（若任务管理器已开则切到解锁页签） |
| `rs-launcher` / `ReShell` / `rs --mcp` → `rs.exe` | Named Pipe (`\\.\pipe\WinRust.Search.<drive>`) | 新增查询动词 `DIR_ONLY <q>`（对话框跳转专用）、`CONTENT <scope> <q>`、`STATUS`、`WAKE` | 兼容现有文件名搜索，新增休眠唤醒与正文流式取消（Cancel Token） |
| `rust-explorer` → `ReShell`（对话框助手） | 共享内存 / 轻量状态文件 `%LOCALAPPDATA%\WinRust\active-tabs.json` | 记录当前打开的 `rust-explorer` 窗口与标签页目录列表（防抖 200ms 写入） | `#32770` 对话框弹出时零 IPC 延迟列出全部打开目录 |
| 外部 AI 客户端 → `rs.exe --mcp` | `stdio` JSON-RPC 2.0 (MCP) | 工具：`search_files`, `search_content`, `list_recent` | 仅当 `search.mcp_enabled == true` 生效，路径先过安全过滤再读盘 |

### 3.3 共享工具抽离
1. **`common/src/zipx.rs`**：将 [plugins/rust-explorer/src/zipx.rs](../../plugins/rust-explorer/src/zipx.rs) 的纯 Rust ZIP/7z 引擎下沉至 `common`，同时服务于：`rust-explorer` 压缩/浏览、`photoview --quicklook` 压缩包目录预览、`rs.exe` 正文搜索解压 OOXML（`.docx`/`.xlsx`/`.pptx`）。
2. **`common/src/locksmith.rs`**：封装两层文件占用查询：
   - L1（免提权默认）：`RmStartSession` → `RmRegisterResources` → `RmGetList`（支持文件与目录递归枚举子项）；
   - L2（按需 UAC 提权）：`NtQuerySystemInformation(SystemExtendedHandleInformation)` + 独立超时工作线程调用 `NtQueryObject`（防止命名管道阻塞死锁），支持展示内核占用并可选关闭指定句柄。
3. **`common/src/store.rs` & `common/src/redact.rs`**：原子写盘 + CRC32 校验 + 可选 `CryptProtectData`/`CryptUnprotectData` (Windows DPAPI) 封装；以及诊断日志 10 维脱敏（用户名、邮箱、IP、Token、路径脱敏，为 Phase 4 准备）。

---

## 4. 六大功能域详细设计

### 域 1：持久化剪贴板历史（`plugins/topbar/src/hist.rs` 升级）

- **进程归属**：监听与主浮窗均留在 `topbar.exe`（常驻监听本就存在；原生 D2D 浮窗保证 `<20ms` 瞬开，不拖累任务栏主消息循环）。
- **数据模型与存储**：
  - 索引文件：`%LOCALAPPDATA%\WinRust\clipboard\history.bin`（紧凑自定义二进制格式 + 头部魔数 + 版本号 + CRC32 + 自动 `.bak` 回退）；
  - 媒体目录：`%LOCALAPPDATA%\WinRust\clipboard\blobs\<sha256>.png` / `.rtf` / `.html`（按内容哈希自动去重）；
  - 单条记录元数据：`id`, `timestamp`, `kind (Text | Image | RichText | FileDrop | Color)`, `preview_text`, `blob_hash`, `byte_size`, `source_exe`, `source_title`, `pinned`, `group_id`。
- **采集与隐私防护**：
  - 在 `WM_CLIPBOARDUPDATE` 回调中，先检测 Windows 隐私格式（`ExcludeClipboardContentFromMonitorProcessing`、`CanIncludeInClipboardHistory`、`Clipboard Viewer Ignore`）以及前台/剪贴板所有者进程是否命中 `excluded_processes`；命中则**直接忽略且不落盘**；
  - 图片在后台工作线程编码为 PNG 落盘，绝不阻塞 `topbar` UI 线程；超过 `max_items` / `max_blob_mb` / `retention_days` 时后台按 LRU 清理未置顶项与孤儿 blob。
- **D2D 浮窗交互**：
  - 遵循 `winrust-common::style` 8 套主题，在光标/屏幕安全区瞬开；
  - 顶部搜索框（支持模糊 & 拼音过滤）+ 分类标签（全部 / 文本 / 图片 / 富文本与颜色 / 置顶分组）；
  - 快捷键：`Alt+1..9` 瞬贴前 9 项、`Enter` 原格式粘贴、`Shift+Enter` 纯文本粘贴、`Ctrl/Shift` 多选按点击顺序合并粘贴（支持换行/空格分隔）、`F2` 内联编辑文本、`Del` 批量删除；
  - 通用拖拽粘贴（`DoDragDrop` + `IDataObject`，兼容浏览器、终端、AI IDE）；图片项右键支持调用 `rust-capture --ocr-file` 或 `rust-capture --pin-clipboard`。

---

### 域 2：截屏标注、贴图与 OCR（新增 `plugins/rust-capture/` → `rust-capture.exe`）

- **进程生命周期**：按需启动；当选区取消/保存完成且**当前存活贴图数为 0** 时立即退出释放全部 RAM/VRAM。
- **渲染管线**：Direct2D 1.1 + DirectComposition（支持 Per-Monitor V2 真像素多屏高 DPI 与 60–240Hz 刷新率）。
- **核心子模块**：
  1. **选区与捕获 (`capture.rs`)**：
     - 冻结全虚拟桌面帧（`BitBlt CAPTUREBLT` 或 DXGI Desktop Duplication，多屏坐标对齐）；
     - 启动时异步枚举可见顶层窗口 + 按需 `UIAutomation` 控件边界，实现零卡顿智能吸附；
     - 像素放大镜（默认虚线十字网格 + 8 种颜色格式：HEX/RGB/HSL/HSV/CMYK 等，按 `C` 复制色值，按 `Tab` 切格式）；
     - 选区历史与固定预设（`Shift+F1` 重复上次区域，`R` 轮切保存的固定区域）；完成动作解耦（独立勾选自动复制 / 自动保存 / 另存为）。
  2. **矢量标注引擎 (`markup.rs`)**：
     - 对象模型全矢量保留（选区未提交前均可二次选中/拖拽/改色/撤销重做）；
     - 工具集：矩形、椭圆、多样式箭头、自由画笔、荧光高亮、文字输入框、**自愈编号徽章**（删除 `#2` 后 `#3` 自动重排为 `#2`）、像素马赛克/高斯模糊、**圆角阴影美框（Beauty Frame）**。
  3. **桌面置顶贴图 (`pin.rs`)**：
     - `F3` 将当前选区或剪贴板图片/文本转为 `WS_EX_TOPMOST` 无边框贴图窗；
     - 120Hz 鼠标锚点阻尼缩放、8 向边缘缩放、`Ctrl+滚轮` 透明度、幽灵点击穿透模式、32 色分组标签与一键磁吸平铺；
     - **冷内存治理（PinMemoryGovernor）**：贴图静止超过 `pin_cold_compress_sec`（默认 30s）后，自动释放 GPU 位图纹理，仅保留无损 PNG/LZ4 压缩字节在内存中（4K 贴图常驻内存下降 ~90%），悬停/缩放时 `<16ms` 毫秒解压还原。
  4. **双层离线 OCR (`ocr.rs`)**：
     - 抽象 `trait OcrBackend { fn recognize(&self, bgra: &[u8], w: u32, h: u32) -> Result<Vec<OcrLine>>; }`；
     - **默认后端 `WinRtOcr`**：调用 `windows::Media::Ocr::OcrEngine`，0 额外体积，开箱在截屏和贴图上提供 **Live Text 划选/复制文字**；
     - **扩展后端 `OnnxOcr`（按需下载）**：在 `rust-settings` 提供离线模型包管理（检测 `%LOCALAPPDATA%\WinRust\models\ocr\`），用户下载后自动切换为高精度中英日韩多语混排与表格识别，全程 100% 本地推理。
  5. **Phase 3 进阶扩展**：
     - **滚动长截图 (`scroll.rs`)**：选区后启动自动/手动滚动拼接，基于行特征哈希/归一化互相关对齐，自动剔除吸顶导航栏，带实时侧边缩略图预览与首尾无损裁剪；
     - **1:1 原位翻译 (`translate.rs`，默认关闭)**：仅在用户显式启用并配置 BYOK（OpenAI/DeepSeek/DeepL）或本地 Ollama 端点时可用，基于 OCR 文本框估算背景色抹除原文、保护代码片段并 1:1 回填译文，支持 0ms 原文/译文切换。

---

### 域 3：极速搜索、正文检索、本地 MCP 与文本扩展（`plugins/rust-search/` 升级）

- **3 档内存策略 (`rs.exe`)**：
  - `fast`：全内存常驻（现状行为）；
  - `balanced`（**默认**）：USN 监控保持运行，闲置 `idle_trim_sec`（默认 120s）后调用 `SetProcessWorkingSetSizeEx` / `EmptyWorkingSet` 收缩物理内存占用；
  - `sleep`：闲置 `idle_sleep_sec`（默认 300s）后确认 `RSIDX001` 快照已同步，主动清空内存 `Index` 释放到近 0 MB；当命名管道收到 `Alt+Space` / CLI / MCP 请求时，先快速从磁盘快照加载（几十 ms），后台再补齐增量 USN。
- **搜索源与匹配升级 (`rs-launcher` + `quick.rs`)**：
  - **离线浏览器书签 (`bm:` / `b:` 及可选混排)**：扫描 Chrome/Edge/Brave/Vivaldi 的 `Bookmarks` JSON 与 Firefox `places.sqlite`（只读拷贝避免锁冲突），离线提取并缓存站点真实 Favicon，零联网；
  - **中文拼音/首字母匹配**：内嵌紧凑 Unicode CJK 拼音首字母与全拼表，支持无空格首字母（如 `wx` 命中 `微信`）和混合英文匹配；
  - **Workspaces 快捷启动 (`ws:`)**：直接检索 `config.json` 中保存的工作区快照并一键恢复。
- **文档正文全文检索 (`content:`)**：
  - 语法：`content:<关键词>` 或 `content:*.rs <关键词>` 或 `content:D:\proj <关键词>`；
  - 执行管线：MFT 索引预筛选候选文件 → **强制跳过云端占位文件**（`FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`）与超过 `content_max_file_mb` 的文件 → 多线程 SIMD（`memchr`）流式匹配文本/源码、OOXML（经 `common::zipx` 内存流式解压 XML 提文本）、PDF 文本层 → 返回高亮上下文片段（支持单击复制命中行）+ 支持输入变化时通过 `AtomicBool` 毫秒级取消旧任务。
- **本地 AI MCP Server (`rs --mcp`)**：
  - 仅在 `search.mcp_enabled == true` 时工作，未开启时返回清晰错误码；
  - 通过 `stdio` 实现标准 MCP JSON-RPC，提供 `search_files`（文件名/路径过滤）、`search_content`（受限于 `max_matches` 与单次字节上限）与 `list_recent`；
  - 每次返回前强制经过硬编码 + 用户自定义 `mcp_deny_globs` 双重过滤（默认屏蔽 `.ssh`、`.env*`、`.aws`、`.gnupg`、浏览器凭据与密钥文件）。
- **文本扩展器双层升级（[mods_rt.rs](../../plugins/rust-search/src/mods_rt.rs)）**：
  - **零开销不变量**：`text_expander.enabled == false` 或规则与 Rhai `expand` 均为空时，**绝对不安装低级键盘钩子**；
  - **声明式层**：支持立即触发/分隔符触发、全半角标点自动兼容（中文输入法下打 `；date` 也能匹配 `;date`）、15 个内置动态宏（`{{date}}`, `{{date+Nd}}`, `{{time}}`, `{{weekday}}`, `{{timestamp}}`, `{{uuid}}`, `{{user}}`, `{{clip}}`, `{{cursor}}` 光标回退定位等）；
  - **安全与无污染**：检测到密码管理器前台窗口自动暂停；展开长文本借道剪贴板时自动附加 Windows 剪贴板隐私格式标记并在粘贴后还原原剪贴板内容，**不污染 `topbar` 剪贴板历史**；
  - **高级层**：继续完全兼容现有 Rhai 脚本 `expand` 块。

---

### 域 4：文件工作流四件套（`photoview` + `rust-explorer` + `rtaskmgr-win32` + `ReShell`）

1. **`photoview.exe` 现代化看图器**：
   - 渲染引擎从 GDI 升级为 **Direct2D 1.1**，实现 60–240Hz VSync 鼠标指针锚点阻尼缩放、拖拽惯性、背景虚化/棋盘格、底部悬停缩略图胶片条（后台线程池异步预解码相邻 ±3 张）、无损旋转/水平垂直翻转；
   - 解码管线：WIC 作为快速基准 + 宽松协议纯 Rust 解码器补齐 **WebP / AVIF / SVG (`resvg`) / GIF·APNG·WebP 动图帧控制与逐帧步进 / PSD / TGA / QOI / 相机 RAW 内嵌预览**；
   - 内置可逆格式关联管理器（修改 `HKCU\Software\Classes` 并写入备份表，卸载或取消勾选时 100% 还原原关联）。
2. **`Space` QuickLook 快速预览（`photoview.exe --quicklook <path>`）**：
   - **触发源**：
     - `rust-explorer` 列表选中项按 `Space`；
     - `rs-launcher` 搜索结果按 `Space`；
     - **原生 Windows Explorer（Express 模式，可开关）**：由 `ReShell` 监听 `Space` 键，仅在前台为 `CabinetWClass` / `Progman` / `WorkerW` 且当前焦点在列表视图（排除重命名编辑框 `Edit` 和地址/搜索框）时通过 COM `IShellWindows` 获取选中路径并唤起 QuickLook；
   - **单实例毫秒切换**：已打开 QuickLook 时，用户按上下左右方向键，由宿主通过命名管道发 `SWITCH <new_path>`，实现无窗口重建的顺滑切换；
   - **内置预览器**：图片/SVG/动图（复用看图解码器）、源码与文本（轻量语法高亮 + 行号）、Markdown（渲染视图）、PDF（`Windows.Data.Pdf` 逐页渲染）、ZIP/7z（复用 `common::zipx` 展示内部树形目录与压缩比）、TTF/OTF 字体样本、音视频（Windows Media Foundation 真实播放 + 进度条 + 静音控制）。
3. **File Locksmith 文件占用解锁（零常驻）**：
   - 复用 `common::locksmith`；
   - 三个入口统一调起 `rtaskmgr-win32.exe --unlock <path>`（或在 `rust-explorer` 内嵌同款弹窗）：
     1. `rust-explorer` 文件/目录右键菜单；
     2. 原生 Explorer 用户级右键菜单（`HKCU\Software\Classes\*\shell\WinRustLocksmith` 与 `Directory\shell`，零 Shell DLL 注入，关闭开关或卸载立即清理）；
     3. `rtaskmgr-win32` 工具栏入口；
   - 支持查看占用进程树、路径、PID、安全关闭窗口 / 终止进程，遇到系统级占用时提供 **“以管理员深度扫描 / 强解句柄”** UAC 提权按钮。
4. **文件对话框助手（`ReShell` 挂载，默认开启可关）**：
   - 通过低开销 `SetWinEventHook(EVENT_OBJECT_SHOW)` 仅监控标准 `#32770` 通用文件对话框（关闭即卸钩）；
   - 在对话框底部贴边停靠轻量 Win32/D2D 跳转条：自动读取 `active-tabs.json` 中的 `rust-explorer` 标签页 + COM 查询原生 Explorer 打开目录 + 最近常用目录；
   - 支持 `Ctrl+G` 唤起内联搜索框（调用 `rs.exe` `DIR_ONLY` 毫秒搜全盘文件夹），一键跳转；
   - **另存为文件名防覆盖铁律**：跳转前读取对话框 `ComboBoxEx32`/`Edit` 中的当前文件名，导航到新目录完成后自动还原该文件名。

---

### 域 5：窗口管理与全局输入套件（`topbar` + `ReShell` + `rust-settings`）

1. **增强 `Alt+Tab` & 同应用 `Alt+\``（升级 [topbar/src/thumbs.rs](../../plugins/topbar/src/thumbs.rs)）**：
   - 保留现有 DWM 实时缩略图网格与低内存特性；
   - 升级：呼出后直接敲键盘即可实时筛选窗口（标题/进程名/拼音），数字键 `1–9` 直达，中键或 `W` 快捷关闭窗口，支持“仅当前虚拟桌面 / 全部桌面”切换；
   - 新增独立 `Alt+\``（同进程窗口轮切），完整支持 UWP (`ApplicationFrameWindow`) 与多屏焦点恢复。
2. **SnapZones 磁吸分屏 + Workspaces 工作区（`topbar` 运行时 + `rust-settings` `egui` 编辑器）**：
   - **SnapZones**：升级 `topbar` 现有边缘半屏吸附；按住配置的触发修饰键（默认 `Shift`）拖动窗口时，按需弹出零常驻显存的 D2D 半透明分区覆盖层，支持自定义网格/比例、多显示器独立模板、跨区合并（同时按住 `Ctrl`）及 `Win+Alt+0..9` 快捷键定位；
   - **Workspaces**：一键捕获当前屏幕所有可见窗口的坐标、显示器拓扑、可执行路径、以及针对 `rust-explorer`/Explorer/VS Code/Windows Terminal 的工作目录或项目路径，存为配置快照；支持从 `rs-launcher`（`ws:`）或生成桌面 `.lnk` 一键拉起并精准归位窗口；
   - **窗口小工具**：快捷切换窗口置顶（Always-on-Top）+ 可选焦点高亮细边框 + 标题栏/快捷键调透明度。
3. **远程桌面防卡键 & 热键穿透（`ReShell`，默认开启）**：
   - 监听前台窗口变化，命中 `remote_processes`（`mstsc`, RustDesk, ToDesk, Parsec, Moonlight 等）时自动对本地低级键盘/鼠标钩子放行（passthrough），避免远控端热键失效；
   - 提供全局 `Ctrl+Alt+Backspace`（及可选双击右 `Ctrl`）一键向系统发送所有处于卡死状态的 `Ctrl`/`Alt`/`Shift`/`Win` 抬起事件（`SendInput` `KEYEVENTF_KEYUP`）。
4. **全局鼠标手势 & 键盘重映射（`ReShell`，默认关闭 = 0 钩子）**：
   - **鼠标手势**：右键拖动识别（上下左右组合 + 轨迹浮层 + 默认停顿取消防误触）、屏幕左右/顶部边缘滚轮调音量或亮度（复用 `rust-settings` 现有 WASAPI 与 DDC/CI 能力）、**全屏独占/无边框游戏检测 + 33 类主流 CAD/3D/设计软件默认 0ms 自动穿透**、手势动作支持内置命令或直接触发任意 **WinRust Rhai Mod 动作**；
   - **键盘重映射 & `CapsLock` 导航层**：支持单键/组合键映射、静默启动程序与参数、按住 `CapsLock` 激活 `I/J/K/L` 方向键与 `U/O/H/N` 编辑层、按前台应用（per-app profile）生效；强制内置防锁死护栏（禁止覆盖 `Ctrl+Alt+Del` / 鼠标左键，并提供 5 秒无人确认自动回滚安全机制）。

---

### 域 6：统一设置中心与可视化编辑器（`plugins/rust-settings/` 升级）

- **混合 UI 策略**：
  - `rust-settings` 原有系统设置页（显示/声音/Wi-Fi/蓝牙/电源/更新等）保持稳定运行；
  - 新增 **“生产力中心（Productivity）”** 板块，按需拉起基于 **`egui`（`MIT OR Apache-2.0`）** 的现代化交互编辑器窗口（不打开时 0 进程、0 RAM、0 VRAM），统一承载：
    1. **模块总览与开关面板**（一目了然看到每个模块的启用状态、内存/钩子占用状态）；
    2. **全局热键矩阵与实时冲突检测器**（支持按键录制、一键恢复默认、Express 接管开关）；
    3. **SnapZones 1:1 磁吸画布编辑器**（可视化分割/合并/命名多屏分区）与 **Workspaces 管理中心**；
    4. **文本扩展器规则表与实时沙盒测试框**；
    5. **鼠标手势绑定表（含 Rhai 脚本选择）与键盘重映射/应用配置表**；
    6. **内存与 OCR 模型管理**（`rs` 3 档内存策略、剪贴板容量/加密清理、按需下载/卸载离线 OCR 模型包）；
    7. **Phase 4 预留页**：AES-256-GCM 端到端加密配置备份/同步（OneDrive/网盘目录/WebDAV/S3）与一键脱敏诊断包导出。

---

## 5. 依赖与许可证清白清单（推荐选型）

所有新增依赖均经过宽松协议审核，保持 `Cargo.lock` 干净：

| 能力领域 | 推荐 Crate / 系统 API | 协议 | 使用范围 |
| :--- | :--- | :--- | :--- |
| 配置与 IPC 序列化 | `serde` + `serde_json` | `MIT OR Apache-2.0` | `common` 配置与 MCP JSON-RPC |
| 可视化配置编辑器 UI | `egui` + `eframe` (或 `egui-winit` + 轻后端) | `MIT OR Apache-2.0` | 仅 `rust-settings` 按需编辑窗口 |
| SIMD 正文搜索 | `memchr` | `Unlicense OR MIT` | `rs.exe` `content:` 流式扫描 |
| 剪贴板/Blob 哈希与校验 | `sha2`（已在 `rust-search` 使用）+ `crc32fast` | `MIT OR Apache-2.0` | `common::store` |
| 现代图片解码 | WIC + `image` (精选 feature: `webp`/`gif`/`png`/`jpeg`/`tga`/`qoi`) + `resvg` (SVG) + 宽松协议 AVIF/RAW crate | `MIT` / `Apache-2.0` / `BSD` | 仅 `photoview.exe` |
| 离线 OCR / PDF / 音视频 | `windows` crate WinRT (`Media_Ocr`, `Data_Pdf`, `Win32_Media_MediaFoundation`) | `MIT OR Apache-2.0` | `rust-capture` / `photoview`（0 额外体积） |
| 可选高精度 OCR（按需下载） | `ort` (ONNX Runtime 动态加载) | `MIT OR Apache-2.0` | `rust-capture` 可选插件模式 |
| 代码高亮 / Markdown | 轻量纯 Rust 词法着色 + `pulldown-cmark` | `MIT` | `photoview --quicklook` |

---

## 6. 质量门槛、可逆性与验收标准

每个 Phase 合并主干前必须全部通过以下硬性门禁：
1. **编译与单测**：`cargo test --workspace` 及 `plugins/rust-search` 测试 100% 通过，无新增未处理 `unwrap()` 导致宿主崩溃。
2. **零开销不变量验证**：
   - 关闭可选模块（鼠标手势、键盘重映射、文本扩展、对话框助手、MCP）后，验证对应进程 **0 低级钩子、0 轮询定时器、0 额外线程**；
   - `rust-capture.exe` 无贴图关闭后、以及 `photoview.exe --quicklook` 关闭后，进程完全退出（0 RAM / 0 VRAM）。
3. **多语言与主题一致**：所有用户可见字符串走 `t!/tf!`（至少完整覆盖 `zh` / `en` / `ru`），浮窗自动跟随 `winrust-common::style` 8 套主题实时切换。
4. **完全可逆卸载验证**：执行 `Remove WinRust` 及单模块关闭时，验证 `HKCU` File Locksmith 右键、`photoview` 文件关联、Express 热键接管、服务设置全部恢复到安装前快照状态。
5. **合规自查**：提交前核对 `Cargo.lock` 无 GPL/AGPL/专有协议依赖，且无第三方受限源码拷贝。

---

## 7. 分阶段与并行实施路线图

为便于后续直接切分为独立任务或通过并行子 Agent / `/teamwork` 推进，将全部工作拆解为 **无文件冲突的并行泳道**：

```mermaid
flowchart LR
    P0["Phase 0: 共享底座\ncommon: config.rs / store.rs\nlocksmith.rs / zipx.rs\n修复 Ctrl+Alt+T 冲突"]

    subgraph P1["Phase 1: 高频刚需闭环（可 3 路并行）"]
        P1A["泳道 A: topbar\n持久化剪贴板 + D2D 浮窗"]
        P1B["泳道 B: rust-capture\n截屏/吸附/标注/F3贴图/WinRT OCR"]
        P1C["泳道 C: explorer + rtaskmgr\n零常驻 File Locksmith"]
    end

    subgraph P2["Phase 2: 搜索与看图护城河（可 2 路并行）"]
        P2A["泳道 A: rust-search\nbm:书签/拼音/SIMD正文\n3档内存 / rs --mcp"]
        P2B["泳道 B: photoview\nD2D 升级/多格式/胶片条\n--quicklook (含 Explorer 触发)"]
    end

    subgraph P3["Phase 3: 外壳效率完全体（可 3 路并行）"]
        P3A["泳道 A: topbar + settings(egui)\n增强 Alt+Tab/Alt+` · SnapZones\nWorkspaces · 热键冲突面板"]
        P3B["泳道 B: ReShell + mods_rt\n对话框 Ctrl+G · 远程防卡键\n文本扩展可视化 · 可选手势/键位"]
        P3C["泳道 C: rust-capture 进阶\n按需 ONNX OCR · 滚动长截图\n可选 BYOK/Ollama 1:1 翻译"]
    end

    P4["Phase 4: 生态与品质\nAES-256-GCM 加密备份同步\n脱敏诊断导出 · 演示聚光灯/Keycast"]

    P0 --> P1A & P1B & P1C
    P1A & P1B & P1C --> P2A & P2B
    P2A & P2B --> P3A & P3B & P3C
    P3A & P3B & P3C --> P4
```

### 建议推进顺序
1. **第一步（单主线必先落地）**：完成 **Phase 0（`common/` 底座）**，锁定 `config.json`、热广播、原子存储、`zipx` 下沉与 `locksmith` 核心，并补齐单元测试。
2. **第二步（Phase 1 并行爆发）**：3 条泳道互不踩文件（`topbar/hist.rs`、`plugins/rust-capture/`、`rust-explorer`+`rtaskmgr`），可并行交付第一批可日常 dogfooding 的核心体验。
3. **第三步（Phase 2–3 稳步推进）**：先打通 `rust-search` 与 `photoview --quicklook`，再引入 `rust-settings` 的 `egui` 可视化编辑中心把 SnapZones / Workspaces / 文本扩展 / 手势 / 键位统一串联起来。
