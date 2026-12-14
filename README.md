# clipon. for Windows

对标 **LAN-SOLO (`lan-solo.com`)** 旗下原生剪贴板效率工具 **`clipon.`** 打造的 Windows 10/11 原生桌面应用。基于 **Tauri 2 + Rust + React 19 + TypeScript** 构建，遵循 **本地优先（Local-First）、零遥测（Zero Telemetry）、落盘全加密（DPAPI + AES-256-GCM）、全键盘与单击极速流** 的设计哲学。

> 📖 **新手与进阶必读**：[**点击查看《clipon. for Windows 完整使用说明书》(docs/USER_GUIDE.md)**](./docs/USER_GUIDE.md) · [系统架构设计 (docs/ARCHITECTURE.md)](./docs/ARCHITECTURE.md)

---

## 核心功能特性

1. **全格式剪贴板自动捕获**
   - **文本与富文本**：同时保留 `CF_UNICODETEXT` 与 Windows `HTML Format` 富文本片段，支持 `Enter` 原样粘贴与 `Shift+Enter` 纯文本粘贴。
   - **代码自动识别与高亮**：自动检测 JSON、SQL、Rust、TypeScript/JS、Python、HTML、CSS、Shell，提供语法高亮预览、一键美化/压缩 JSON 与空行清理。
   - **颜色色卡与转换**：自动识别 `#HEX`、`rgb()`/`rgba()`、`hsl()`/`hsla()`，渲染实时色卡、一键复制转换色值，并计算深浅背景 WCAG 对比度。
   - **高清图片与截图**：捕获截图与复制图像，自动生成缩略图并将无损 PNG 原图通过 `AES-256-GCM` 独立加密落盘，选中即可无损回写系统剪贴板并粘贴。
   - **资源管理器文件/文件夹 (`CF_HDROP`)**：完整捕获并还原多文件复制对象，既可原样粘贴文件，也可按 `Shift+Enter` 粘贴路径清单。
   - **来源应用追踪**：自动关联前台/剪贴板所属进程（如 `Code.exe`、`chrome.exe`、`explorer.exe`）。

2. **长按 `Ctrl+V` 极速唤起与单击即贴浮窗（无缝自动粘贴）**
   - 默认支持 **长按 `Ctrl+V`（≥ 240ms，阈值可调）**：短按照常粘贴最新一条；长按自动弹出历史面板（保持按住 `Ctrl` 点按 `V` 可逐条快速切换），松开 `Ctrl` 后窗口稳稳保持打开，**鼠标悬停实时预览、左键单击一下（或按 `Enter`）立即复制粘贴回原窗口并自动关闭**（点击浮窗外部或按 `Esc` 自动取消收起；设置中也可选开启「松开 `Ctrl` 即自动粘贴」模式）。同时支持开启 **双击 `Ctrl`** 呼出，并保留 `Alt+Shift+V` 全局热键兜底。
   - 记录唤起前焦点窗口 `HWND`，按下 `Enter` 或 `Alt+1~9` 自动隐藏面板、切回刚才正在输入的光标窗口并合成纯净 `Ctrl+V` 完成粘贴。

3. **Paste Stack 顺序粘贴栈 (`Alt+Shift+B`)**
   - 开启 **自动收集模式** 后，连续复制多段素材将自动按序入栈；也可在历史列表中按 `Ctrl+S` 手动入栈。
   - 支持 **FIFO（先进先出）** 与 **LIFO（后进先出）** 两种出栈顺序。
   - 支持按 `Alt+Shift+B` 在目标表单/文档中逐条顺序粘贴，或选择分隔符（换行、Markdown 列表、编号清单、逗号、空格）**一键合并全部粘贴**。

4. **Snippets 常用片段与动态变量**
   - 支持按分类与快捷触发词（如 `/daily`、`/commit`、`/review`）管理高频模板。
   - 内置动态占位符自动展开：`{{date}}`、`{{time}}`、`{{datetime}}`、`{{clipboard}}`、`{{uuid}}`。

5. **密码管理器零泄露防护与自定义排除规则**
   - 原生识别 Windows 官方剪贴板隐私标准格式：`ExcludeClipboardContentFromMonitorProcessing`、`CanIncludeInClipboardHistory=0`、`Clipboard Viewer Ignore`。
   - 内置 `1Password.exe`、`Bitwarden.exe`、`KeePassXC.exe`、`KeePass.exe`、`Enpass.exe` 进程黑名单及 PEM 私钥正则过滤，支持随时新增自定义进程或正则排除规则。

6. **本地静态加密与自有存储端到端同步（BYO-Storage E2EE Sync）**
   - **本地存储**：256-bit 主密钥由 **Windows DPAPI (`CryptProtectData`)** 绑定当前系统账户保护，SQLite 正文与图片缓存均采用 `AES-256-GCM`（每条独立 96-bit CSPRNG Nonce）加密。
   - **跨设备同步**：将固定项（Pinned，含加密图片）与常用片段（Snippets）通过 **`Argon2id` + `AES-256-GCM`** 端到端加密为 `clipon-pinned-sync.vault`，可指向 OneDrive、Dropbox、坚果云、群晖 Drive 或任意同步文件夹完成多端加密合并同步。

---

## 键盘快捷键一览

| 快捷键 | 作用域 | 功能说明 |
| :--- | :--- | :--- |
| `长按 Ctrl + V` | 全局（默认开启，可调阈值/开关） | 短按正常粘贴；长按弹出面板（按住 `Ctrl` 点 `V` 可切项），松开 `Ctrl` 保持窗口打开，**单击条目或按 `Enter` 立即粘贴并关闭** |
| `鼠标悬停 / 左键单击` | 浮窗列表内 | 悬停实时预览详情；**左键单击一下立即粘贴到原窗口并关闭浮窗**（右键仅固定预览） |
| `双击 Ctrl` | 全局（设置中可选开启） | 连按两下左/右 `Ctrl` 呼出或隐藏面板 |
| `Alt + Shift + V` | 全局（可自定义） | 呼出 / 隐藏 `clipon.` 搜索浮窗 |
| `Alt + Shift + B` | 全局（可自定义） | 从 Paste Stack 弹出下一条并自动粘贴至当前窗口 |
| `↑` / `↓` | 浮窗内 | 上下移动选中剪贴板条目 |
| `Enter` | 浮窗内 | 原格式粘贴当前条目到原焦点窗口 |
| `Shift + Enter` | 浮窗内 | 剥离样式纯文本粘贴（文件条目则粘贴文件路径） |
| `Alt + 1` ~ `Alt + 9` | 浮窗内 | 直接快速粘贴列表第 1 ~ 9 条 |
| `Ctrl + P` | 浮窗内 | 固定 / 取消固定当前条目（固定项永久免于自动清理） |
| `Ctrl + S` | 浮窗内 | 将当前条目推入 Paste Stack 粘贴栈 |
| `Delete` | 浮窗内（非输入框焦点） | 彻底删除当前条目及加密磁盘文件 |
| `/` | 浮窗内 | 快速聚焦顶部模糊搜索框 |
| `Ctrl + 1` ~ `Ctrl + 4` | 浮窗内 | 切换「历史检索 / 粘贴栈 / 常用片段 / 规则与安全」标签页 |
| `Esc` | 浮窗内 | 清空搜索词或隐藏浮窗至系统托盘 |

---

## 本地构建与测试指南

### 环境依赖
- **Windows 10 / 11 (x64)**
- **Node.js** `v20+`
- **Rust** `1.85+`（`x86_64-pc-windows-msvc`）与 **MSVC C++ Build Tools / Windows SDK**
- **Microsoft Edge WebView2 Runtime**（Windows 10/11 系统内置）

### 常用命令

```powershell
# 1. 安装前端依赖
npm install

# 2. 运行前端单元测试 (Vitest)
npm test

# 3. 运行前端生产构建 (TypeScript + Vite)
npm run build

# 4. 运行 Rust 后端加密、分类器、粘贴栈、键盘钩子、SQLite 与端到端同步测试
cd src-tauri
cargo test --lib

# 5. 编译独立可运行的 Windows Release 桌面程序
cargo build --release --features tauri/custom-protocol
```

编译产物与 GitHub Releases 下载选择：
- **单文件智能兼容版 (`clipon.exe`, ~11 MB)**：自动复用系统 WebView2 或本机 Microsoft Edge (`EdgeCore`) 内核，完美兼容未注册当前账户 WebView2 注册表项的企业内网云桌面（VDI）。
- **内网零依赖离线全内置版 (`clipon-win-x64-offline-portable.zip`)**：自带 `WebView2Runtime/` 固定内核目录，适用于连 Edge 浏览器都未安装且断网的纯内网机器 / Win10 LTSC，解压即用。

---

## 开源许可 (License)

本项目基于 [MIT License](./LICENSE) 开源。
