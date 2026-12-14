<h1 align="center">
  <img src="data/icons/io.github.mrcook1e.TelegramAdwaita.svg" alt="Telegram Adwaita" width="192" height="192"/>
  <br>
  Telegram Adwaita
</h1>

<p align="center"><strong>A native Linux Telegram client built with Rust, GTK 4, Libadwaita, and TDLib</strong></p>

<p align="center">
  <img width="600" src="data/resources/screenshots/screenshot1.png" alt="Screenshot"/>
</p>

**Telegram Adwaita** is an actively modernized fork of [Paper Plane](https://github.com/paper-plane-developers/paper-plane) targeting **GTK 4 (`0.11`)**, **Libadwaita (`0.9`)**, and **TDLib `1.8.61+` (`tdlib-rs 1.4`)** on Linux/Wayland, aiming for 90–120 FPS performance and feature parity with Telegram Desktop.

## Roadmap & Documentation

- [PLAN.md](PLAN.md) — Master development roadmap (M0–M8)
- [docs/PERFORMANCE_OPTIMIZATION.md](docs/PERFORMANCE_OPTIMIZATION.md) — Crash audit & 90–120 FPS optimization plan (M1)
- [docs/TELEGRAM_DESKTOP_FEATURES.md](docs/TELEGRAM_DESKTOP_FEATURES.md) — Telegram Desktop feature parity specification (M2–M6)
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Layers, threads, caches, and GObject models
- [docs/MIGRATION_PLAN.md](docs/MIGRATION_PLAN.md) — M0 migration record and Fedora dependencies
- [docs/UX_DESIGN.md](docs/UX_DESIGN.md) — Visual redesign spec (deferred to M7)

## Build Instructions

### Prerequisites (Fedora)

- Rust toolchain (`rustc`, `cargo`)
- `meson`, `ninja`
- `gtk4-devel`, `libadwaita-devel`
- `libcxx`, `libcxxabi`, `llvm-libunwind` (runtime dependencies for prebuilt `libtdjson`)
- Optional GStreamer plugins (`gstreamer1-plugins-good`, `gstreamer1-libav`) for media playback

### Configure, Build & Run

```shell
meson setup _build -Dprofile=development
meson compile -C _build
./_build/src/telegram-adwaita
```

### Telegram API Credentials

You can supply your own Telegram API credentials from https://my.telegram.org/ either at configure time:

```shell
meson setup _build -Dtg_api_id=ID -Dtg_api_hash=HASH
```

or at runtime via environment variables:

```shell
TELEGRAM_API_ID=ID TELEGRAM_API_HASH=HASH ./_build/src/telegram-adwaita
```

## Acknowledgments

- Forked from [Paper Plane](https://github.com/paper-plane-developers/paper-plane) by Marco Melorio and contributors.
- Architecture originally inspired by [Fractal](https://gitlab.gnome.org/GNOME/fractal) and [Telegram X](https://github.com/TGX-Android/Telegram-X).
