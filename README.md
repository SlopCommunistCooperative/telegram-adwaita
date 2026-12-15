<h1 align="center">
  <img src="data/icons/io.github.mrcook1e.TelegramAdwaita.svg" alt="Telegram Adwaita" width="160" height="160"/>
  <br>
  Telegram Adwaita
</h1>

<p align="center">
  <strong>A fast, native Linux Telegram client built with Rust, GTK 4, Libadwaita, and TDLib</strong>
</p>

<p align="center">
  <a href="#features">Features</a> •
  <a href="#screenshots--animations">Screenshots</a> •
  <a href="#roadmap">Roadmap</a> •
  <a href="#build--run">Build &amp; Run</a> •
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/showcase/01-main-chat-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/showcase/02-main-chat-light.png">
    <img src="docs/showcase/01-main-chat-dark.png" alt="Telegram Adwaita Main Window" width="900"/>
  </picture>
</p>

**Telegram Adwaita** is an actively modernized fork of [Paper Plane](https://github.com/paper-plane-developers/paper-plane) targeting **GTK 4 (`0.11`)**, **Libadwaita (`0.9` / 1.8+)**, **WebKitGTK 6.0 (`webkit6`)**, and **TDLib `1.8.61` (Layer 222)** on Linux/Wayland.

The goal is **90–120 FPS smooth native scrolling** with full **Telegram Desktop feature parity** — zero Electron, zero Qt bloat, pure Rust + GTK4.

---

## Screenshots & Animations

### Live Pure-Rust TGS Lottie Stickers (`tlottie`) & Interactive UI Tour

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/anim-01-tgs-stickers-tlottie.gif" alt="Pure-Rust TGS Stickers"/><br>
      <sub><b>Pure-Rust TGS Lottie (<code>tlottie</code> + <code>flate2</code>)</b> — off-main-thread rasterization &amp; automatic unmap pause</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/anim-02-interactive-ui-tour.gif" alt="Interactive UI Tour"/><br>
      <sub><b>Interactive UI Tour</b> — <code>MediaPlayerBar</code>, <code>@gif</code> inline results, voice recording, live Dark ↔ Light</sub>
    </td>
  </tr>
</table>

### Feature Gallery

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/01-main-chat-dark.png" alt="Main Chat Window (Dark Adwaita)"/><br>
      <sub><b>Main Chat (Dark Adwaita)</b> — Folders, forum topics, pinned bar, <code>MediaPlayerBar</code>, 3-photo album &amp; synced voice note</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/02-main-chat-light.png" alt="Main Chat Window (Light Adwaita)"/><br>
      <sub><b>Main Chat (Light Adwaita)</b> — Full automatic light/dark adaptation across wallpaper, bubbles, reactions &amp; sidebar</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/03-bots-keyboards-inline-dark.png" alt="Bots, Inline & Reply Keyboards"/><br>
      <sub><b>M4 Bots &amp; Keyboards</b> — Inline keyboards, <code>@gif</code> inline media results grid, bot commands &amp; Reply keyboard</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/04-mini-app-webkit6-dark.png" alt="Telegram Mini App on WebKitGTK 6.0"/><br>
      <sub><b>M4.4 Telegram Mini Apps</b> — Native WebKitGTK 6.0 host with <code>TelegramWebviewProxy</code> JS Bridge &amp; Adwaita theme sync</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/05-preferences-dialog-dark.png" alt="Preferences Dialog"/><br>
      <sub><b>M2 Settings Hub</b> — Profile hero, QR code &amp; 8 sections: Account, General, Notifications, Privacy, Devices, Storage, Folders, Proxy</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/06-chat-profile-media-dark.png" alt="Chat Profile & Shared Media"/><br>
      <sub><b>M3.5 Chat Profile</b> — Group/user/channel info, Verified badge &amp; lazy Shared Media tabs (Members, Media, Files, Links, Audio, Voice)</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/07-multiselect-voice-recording-dark.png" alt="Multi-Select & Bulk Actions"/><br>
      <sub><b>M3.5 Multi-Select &amp; Documents</b> — Bulk Copy/Forward/Delete action bar alongside photos, replies &amp; PDF attachments</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/08-emoji-sticker-picker-dark.png" alt="Emoji, Sticker & GIF Picker + Polls"/><br>
      <sub><b>M3.5 Emoji / Sticker / GIF Picker &amp; Polls</b> — Bundled Apple Color Emoji, mood filters, stickers &amp; interactive polls</sub>
    </td>
  </tr>
</table>

---

## Features

### Implemented (M0 – M4)

- **Performance & Stability (M1):** LRU `TextureCache` with 100% async image decoding, `SignalListItemFactory` widget pooling, `ReversedListModel`, debounced `view_messages`, lazy `get_message_properties`, graceful TDLib shutdown, and **149 passing unit tests**.
- **Full Settings (M2):** Multi-section `Adw.PreferencesDialog` — Profile/Account, Notifications & Sounds, Privacy & Blocklist, 2FA & Active Devices/Sessions, Data & Storage + Auto-Download, Proxy (SOCKS5 / HTTP / MTProto + ping), Chat Folders, Appearance (theme, font scale, 24h/12h, animations, Enter/Ctrl+Enter).
- **Rich Messages, Media & Stickers (M3 & M3.5):**
  - Photos, videos, media albums (`media_album_id` responsive collage), fullscreen `MediaViewer`, documents, polls, checklists, contacts, dice, spoilers, quotes, and code blocks.
  - Global `MediaPlaybackService` + top `MediaPlayerBar` (`1× / 1.5× / 2×`, auto-advance), voice notes with 5-bit waveforms, video notes, audio cards, and **PipeWire/GStreamer Opus voice recording**.
  - **Pure-Rust animated TGS stickers & Custom Emoji** (`tlottie` + `flate2`) with LRU caching and unmap pause + unified Emoji / Custom Emoji / Sticker / GIF picker.
  - Reactions + picker, pinned messages bar, in-chat search (`Ctrl+F`), forum topics, multi-select bulk Forward/Copy/Delete, background file cache verifier, and tabbed `ChatInfoWindow` (Shared Media & Members).
- **Bots, Deep Links & Mini Apps (M4):**
  - Unified `tg://` & `t.me/` Deep Link router (`getInternalLinkType`).
  - Bot `/start`, `/` command menu & autocomplete, Inline keyboards (all button types incl. callback spinner & 2FA password), Reply keyboards + `ChooseChatsDialog` (`RequestUsers` / `RequestChat`).
  - `@bot query` inline results panel (auto list/media grid + pagination).
  - **Telegram Mini Apps** via **WebKitGTK 6.0 (`webkit6`)** with `TelegramWebviewProxy` JS Bridge, Adwaita theme sync, Main/Secondary/Back/Settings buttons, and isolated device/secure storage.

---

## Roadmap

We are actively looking for contributors! See [PLAN.md](PLAN.md) and [CONTRIBUTING.md](CONTRIBUTING.md) for detailed specs and open tasks:

| Milestone | Status | Scope |
|---|---|---|
| **M0 – M1** | ✅ Done | GTK4 `0.11` / Libadwaita `0.9` / TDLib `1.8.61` migration, crash fixes, 90–120 FPS optimizations |
| **M2** | ✅ Done | Full Telegram Desktop-style `Adw.PreferencesDialog` (8 sections) |
| **M3 & M3.5** | ✅ Done | Media, albums, pure-Rust TGS (`tlottie`), Custom Emoji, global player, voice recording, multi-select, chat profile |
| **M4** | ✅ Done | Deep links, bot commands, Inline & Reply keyboards, `@bot` inline mode, WebKitGTK 6.0 Mini Apps |
| **M5** | 🔜 Open | **Telegram Stars** & `MessagePaidMedia`, **Premium** (translate, speech-to-text, boosts, statuses), **Gifts & Collectibles**, **Stories** |
| **M6** | 📋 Open | **1-on-1 Calls & Group Video Chats** (TDLib signaling + `ntgcalls`/`tgcalls` + PipeWire + Wayland portals) |
| **M7** | 📋 Open | Visual polish (floating header/composer, remaining `.ui` → `.blp`, CSS media queries) |
| **M8** | 📋 Open | Packaging & distribution (Flatpak, RPM, Arch AUR, Nix) |

### Project Documentation

- [AGENTS.md](AGENTS.md) — Compact architectural rules & workflow guide for AI coding assistants and contributors
- [CONTRIBUTING.md](CONTRIBUTING.md) — How to contribute, pick up M5–M8 or refactoring tasks, and run tests
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Native Linux / Rust / GTK 4 / Libadwaita / TDLib architecture & workspace design
- [docs/ARCHITECTURE_AUDIT.md](docs/ARCHITECTURE_AUDIT.md) — Full codebase audit & parallel refactoring waves (Wave 0–5)
- [PLAN.md](PLAN.md) — Master feature roadmap (M0–M8)
- [docs/TELEGRAM_DESKTOP_FEATURES.md](docs/TELEGRAM_DESKTOP_FEATURES.md) — Full TDLib feature mapping
- [docs/PERFORMANCE_OPTIMIZATION.md](docs/PERFORMANCE_OPTIMIZATION.md) — FPS audit & optimization details

---

## Build & Run

### Prerequisites

**Fedora (43–45+):**
```shell
sudo dnf install rust cargo meson ninja-build \
  gtk4-devel libadwaita-devel webkitgtk6.0-devel \
  sqlite-devel libvpx-devel libshumate-devel \
  gstreamer1-devel gstreamer1-plugins-base-devel \
  libcxx libcxxabi llvm-libunwind \
  gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free pipewire-gstreamer
```

**Arch Linux:**
```shell
sudo pacman -S rust meson ninja gtk4 libadwaita webkitgtk-6.0 sqlite libvpx libshumate libc++ \
  gstreamer gst-plugins-base gst-plugins-good gst-plugin-pipewire
```

**Ubuntu / Debian (24.04+):**
```shell
sudo apt install meson ninja-build libgtk-4-dev libadwaita-1-dev libwebkitgtk-6.0-dev \
  libsqlite3-dev libvpx-dev libshumate-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libc++1 libc++abi1 libunwind-18 gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-pipewire
```

*(Note: WebKitGTK Mini Apps can be disabled with `--no-default-features` if you want a minimal build without `webkitgtk-6.0`.)*

### Configure, Build & Test

```shell
meson setup _build -Dprofile=development
meson compile -C _build

# Run unit tests (reuses meson's target dir for instant incremental runs)
cargo test --target-dir _build/src --bins

# Run the app
./_build/src/telegram-adwaita
```

### Telegram API Credentials

Supply your own Telegram API credentials from [my.telegram.org](https://my.telegram.org/) either at configure time:

```shell
meson setup _build -Dtg_api_id=ID -Dtg_api_hash=HASH
```

or at runtime via environment variables:

```shell
TELEGRAM_API_ID=ID TELEGRAM_API_HASH=HASH ./_build/src/telegram-adwaita
```

---

## Acknowledgments

- Forked from [Paper Plane](https://github.com/paper-plane-developers/paper-plane) by Marco Melorio and contributors.
- TDLib client patterns referenced from [Unigram](https://github.com/UnigramDev/Unigram).
- Pure-Rust animated `.tgs` rendering powered by [tlottie](https://github.com/dkaraush/tlottie).
- Licensed under **GPL-3.0-or-later** — see [COPYING](COPYING).
