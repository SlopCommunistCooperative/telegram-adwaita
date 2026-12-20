<h1 align="center">
  <img src="data/icons/io.github.mrcook1e.TelegramAdwaita.svg" alt="Telegram Adwaita" width="160" height="160"/>
  <br>
  Telegram Adwaita
</h1>

<p align="center">
  <strong>A fast, native Linux Telegram client built with Rust, GTK 4, Libadwaita, and TDLib</strong>
</p>

<p align="center">
  <a href="https://github.com/mrcook1e-ai/telegram-adwaita/discussions">
    <img src="https://img.shields.io/github/discussions/mrcook1e-ai/telegram-adwaita?style=for-the-badge&logo=github&label=Join%20Discussions" alt="GitHub Discussions"/>
  </a>
  <a href="https://github.com/mrcook1e-ai/telegram-adwaita/issues">
    <img src="https://img.shields.io/github/issues/mrcook1e-ai/telegram-adwaita?style=for-the-badge&logo=github" alt="GitHub Issues"/>
  </a>
</p>

<p align="center">
  <a href="#features">Features</a> •
  <a href="#screenshots--animations">Screenshots</a> •
  <a href="#architecture-v2">Architecture v2</a> •
  <a href="#build--run">Build &amp; Run</a> •
  <a href="#community--feedback">Discussions</a> •
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/showcase/01-main-chat-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/showcase/02-main-chat-light.png">
    <img src="docs/showcase/01-main-chat-dark.png" alt="Telegram Adwaita Main Window" width="900"/>
  </picture>
</p>

**Telegram Adwaita** is an actively modernized fork of [Paper Plane](https://github.com/paper-plane-developers/paper-plane) targeting **GTK 4 (`0.11`)**, **Libadwaita (`0.9` / 1.7+)**, **WebKitGTK 6.0 (`webkit6`)**, and **TDLib `1.8.61` (Layer 222)** on Linux/Wayland.

### Debian 13 packages

This fork provides [Debian 13 releases](https://github.com/SlopCommunistCooperative/telegram-adwaita/releases)
for amd64 and arm64. Download the deb matching `dpkg --print-architecture`
and `SHA256SUMS` into an empty directory. From that directory run

```sh
sha256sum --check --ignore-missing SHA256SUMS &&
  sudo apt install ./telegram-adwaita_*_"$(dpkg --print-architecture)".deb
```

Launch **Telegram Adwaita** from the applications menu. The package includes
TDLib 1.8.61 in a private directory and builds with WebKitGTK Mini Apps enabled.
To use your own API credentials, see [Telegram API Credentials](#telegram-api-credentials).

The **Debian packages** workflow builds on native runners for both architectures.
Pushes to `main` and manual runs on `main` produce testable artifacts. To publish,
update `debian/changelog` and push the corresponding tag (e.g. `v0.1.0-1`).
Both packages must pass the tests and installation checks before publication.

The goal is **90–120 FPS smooth native scrolling** with full **Telegram Desktop feature parity** — zero Electron, zero Qt bloat, pure Rust + GTK4.

> 💬 **Want to chat, share feedback, or ask for help?**
> Join our **[GitHub Discussions](https://github.com/mrcook1e-ai/telegram-adwaita/discussions)** (start in the **[Welcome & Feedback thread](https://github.com/mrcook1e-ai/telegram-adwaita/discussions/1)**)! We'd love to hear how it runs on your distro, what bugs you hit, or what you want to see next.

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
      <sub><b>Bots &amp; Keyboards</b> — Inline keyboards, <code>@gif</code> inline media results grid, bot commands &amp; Reply keyboard</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/04-mini-app-webkit6-dark.png" alt="Telegram Mini App on WebKitGTK 6.0"/><br>
      <sub><b>Telegram Mini Apps</b> — Native WebKitGTK 6.0 host with <code>TelegramWebviewProxy</code> JS Bridge &amp; Adwaita theme sync</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/05-preferences-dialog-dark.png" alt="Preferences Dialog"/><br>
      <sub><b>Settings Hub</b> — Profile hero, QR code &amp; 8 sections: Account, General, Notifications, Privacy, Devices, Storage, Folders, Proxy</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/06-chat-profile-media-dark.png" alt="Chat Profile & Shared Media"/><br>
      <sub><b>Chat Profile</b> — Group/user/channel info, Verified badge &amp; lazy Shared Media tabs (Members, Media, Files, Links, Audio, Voice)</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/showcase/07-multiselect-voice-recording-dark.png" alt="Multi-Select & Bulk Actions"/><br>
      <sub><b>Multi-Select &amp; Documents</b> — Bulk Copy/Forward/Delete action bar alongside photos, replies &amp; PDF attachments</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/showcase/08-emoji-sticker-picker-dark.png" alt="Emoji, Sticker & GIF Picker + Polls"/><br>
      <sub><b>Emoji / Sticker / GIF Picker &amp; Polls</b> — Bundled Apple Color Emoji, mood filters, stickers &amp; interactive polls</sub>
    </td>
  </tr>
</table>

---

## Features

- **Native Performance:** Async image decoding (`TextureCache`), pure-Rust animated TGS stickers & Custom Emoji (`tlottie` + `flate2`), WebM VP9+Alpha stickers, off-main-thread GStreamer media pipelines, and PipeWire Opus voice recording.
- **Full Settings:** Multi-section `Adw.PreferencesDialog` — Profile/Account, Notifications & Sounds, Privacy & Blocklist, 2FA & Active Devices/Sessions, Data & Storage + Auto-Download, Proxy (SOCKS5 / HTTP / MTProto + ping), Chat Folders, Appearance (theme, font scale, 24h/12h, animations, Enter/Ctrl+Enter).
- **Rich Messages & Media:** Photos, videos, media albums, fullscreen `MediaViewer`, documents, polls, checklists, contacts, dice, spoilers, quotes, code blocks, global `MediaPlaybackService` + `MediaPlayerBar`, reactions, pinned bar, in-chat search (`Ctrl+F`), forum topics, multi-select bulk actions, and tabbed `ChatInfoWindow`.
- **Bots, Deep Links & Mini Apps:** Unified `tg://` & `t.me/` router, bot `/start` & command autocomplete, Inline & Reply keyboards, `@bot query` inline results panel, and native **WebKitGTK 6.0 (`webkit6`)** Telegram Mini Apps with `TelegramWebviewProxy` JS Bridge.

---

## Architecture v2

The project is actively transitioning to a **Clean-Core Reboot (Gnomogram / Telegram Adwaita v2)** — moving domain state, TDLib transport, chat list sorting, and timeline pagination into a GTK-free single-writer actor core (`tg-foundation`, `tg-transport`, `tg-storage`, `tg-core`, `tg-media`, `tg-webapp`) behind a thin GTK4 / Libadwaita `gio::ListStore` shell.

### Project Documentation

- [AGENTS.md](AGENTS.md) — Architectural invariants & rules for AI coding assistants and contributors
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Clean-Core Reboot v2 architecture, workspace DAG, migration matrix, and phased plan (Phases 0–4)
- [docs/TIMELINE_SPEC.md](docs/TIMELINE_SPEC.md) — Headless `tg-core::timeline` engine, two-edge pagination FSM, album coalescing, and `gio::ListStore` UI contract
- [CONTRIBUTING.md](CONTRIBUTING.md) — Build loop, testing, and active refactoring slices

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

## Community & Feedback

We want to hear from people actually using and testing Telegram Adwaita on Linux:

- **[GitHub Discussions](https://github.com/mrcook1e-ai/telegram-adwaita/discussions)** — General chat, distro/Wayland reports, build Q&A, feature ideas, and Clean-Core v2 architecture talk. Say hi in the **[Welcome thread](https://github.com/mrcook1e-ai/telegram-adwaita/discussions/1)**!
- **[GitHub Issues](https://github.com/mrcook1e-ai/telegram-adwaita/issues)** — Reproducible bug reports and crash logs.
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — Pick up a Clean-Core v2 slice or open a PR.

---

## Acknowledgments

- Forked from [Paper Plane](https://github.com/paper-plane-developers/paper-plane) by Marco Melorio and contributors.
- TDLib client patterns referenced from [Unigram](https://github.com/UnigramDev/Unigram).
- Pure-Rust animated `.tgs` rendering powered by [tlottie](https://github.com/dkaraush/tlottie).
- Licensed under **GPL-3.0-or-later** — see [COPYING](COPYING).
