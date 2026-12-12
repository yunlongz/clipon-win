# Clipon for Windows — Product Research & Architecture Specification

This project is a native Windows implementation inspired by **`clipon.`** by **LAN-SOLO (`lan-solo.com`)** — a local-first, encrypted, keyboard-driven clipboard manager built with **Tauri 2 + Rust + React + TypeScript**.

## Core Capabilities
1. **Multi-Format Clipboard History**: Captures Plain Text, Rich Text/HTML, Code (with automatic language detection & syntax highlighting), Links (URL metadata), Colors (HEX/RGB/HSL live swatches & conversion), Images (screenshots/bitmaps with resolution & encrypted disk blob), and Files/Folders (`CF_HDROP` Explorer file lists).
2. **Quick-Access Overlay**: Triggered via global shortcut (`Alt+Shift+V` by default), keyboard-first navigation (`↑`/`↓`, `Enter` auto-paste to previous active window, `Shift+Enter` paste plain text, `Alt+1..9` quick paste, `Ctrl+P` pin, `Ctrl+S` push to Paste Stack).
3. **Paste Stack (`Alt+Shift+B`)**: Queue multiple clips sequentially (collect mode or manual push), pop & auto-paste one by one in FIFO or LIFO order, or merge & paste all at once with custom separators.
4. **Snippets Engine**: Categorized reusable text/code templates with dynamic placeholders (`{{date}}`, `{{time}}`, `{{datetime}}`, `{{clipboard}}`, `{{uuid}}`).
5. **Privacy Rules & Local Encryption**:
   - Honors Windows clipboard privacy flags (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory`, `Clipboard Viewer Ignore`).
   - Built-in password manager process blacklist (`1Password.exe`, `Bitwarden.exe`, `KeePass.exe`, `KeePassXC.exe`, etc.) + user-configurable app & regex exclusion rules.
   - Local storage encrypted at rest using **Windows DPAPI (`CryptProtectData`) + `AES-256-GCM`**.
6. **BYO-Storage E2E Encrypted Sync**: Syncs Pinned Clips & Snippets to any local/cloud-mounted folder (OneDrive, Dropbox, iCloud, Synology, WebDAV) using **`Argon2id` + `AES-256-GCM`**.
