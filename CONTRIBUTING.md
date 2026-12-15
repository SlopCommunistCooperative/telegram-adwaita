# Contributing to Telegram Adwaita

Thank you for your interest in contributing to **Telegram Adwaita**! We are currently focused on the **Clean-Core Reboot v2** — refactoring the core into a headless Rust Cargo Workspace (`tg-foundation`, `tg-transport`, `tg-storage`, `tg-core`, `tg-media`, `tg-webapp`) behind a thin GTK 4 / Libadwaita `gio::ListStore` shell.

Have a question, idea, or want to coordinate before opening a PR? Jump into **[GitHub Discussions](https://github.com/mrcook1e-ai/telegram-adwaita/discussions)**!

## Quick Dev Loop

```shell
# 1. Fast headless tests for pure workspace crates (no GTK/display needed)
cargo test --workspace --exclude telegram-adwaita

# 2. Configure Meson once (generates src/config.rs)
meson setup _build -Dprofile=development

# 3. Full build (Blueprint .blp, GResources, GSettings, and Rust binary)
meson compile -C _build

# 4. Run binary unit tests (shares Meson's target dir)
cargo test --target-dir _build/src --bins

# 5. Run locally
./_build/src/telegram-adwaita
```

## Architecture Rules & AI Assistants

Before opening a PR (or pointing an AI coding assistant at the repo), read:
- **[AGENTS.md](AGENTS.md)** — Hard architectural invariants (crate boundaries, single-writer actor, `CellScope`/`ViewScope`, timeline rules).
- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)** — Clean-Core Reboot v2 design, workspace DAG, donor migration matrix, and phased plan (Phases 0–4).
- **[docs/TIMELINE_SPEC.md](docs/TIMELINE_SPEC.md)** — `tg-core::timeline` specification, two-edge pagination FSM, album coalescing, and `gio::ListStore` contract.

## Active Work Areas (Phases 0–4)

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for details:
- **Phase 0:** Finish `tg-foundation` strict IDs & UTF-16→UTF-8 span converter, build `crates/tg-transport` (`TdTransport`, `TdlibFfiTransport`, `MockTransport`).
- **Phase 1:** Build `crates/tg-core` (`SessionEngine` single-writer actor, auth FSM, normalized entity store, `BTreeSet<(i64, ChatId)>` chat list with minimal `ListDiffOp`).
- **Phase 2:** Implement `tg-core::timeline` + headless pagination/album stress tests + index-based `GtkListView` over `gio::ListStore`.
- **Phase 3:** Extract `crates/tg-media` (LIFO decode pools + `CancellationToken`, TGS/WebM/audio) and wire `CellScope`.
- **Phase 4:** Extract `crates/tg-webapp`, wire composer (`ViewScope`), forum topics, chat profile, preferences, and Mini Apps over `UiCommand`.

## Pull Request Checklist

- [ ] `cargo test --workspace --exclude telegram-adwaita` passes (new `tg-core` transitions covered by headless `MockTransport` tests).
- [ ] `meson compile -C _build` and `cargo test --target-dir _build/src --bins` succeed cleanly.
- [ ] Zero GTK/GLib dependencies in headless crates (`tg-foundation`, `tg-transport`, `tg-storage`, `tg-core`, `tg-media`, `tg-webapp`).
- [ ] No new `.unwrap()` / `.expect()` / `panic!()` on TDLib updates, `WeakRef::upgrade()`, or optional fields.
- [ ] Never hardcode API keys or personal paths (use `TELEGRAM_API_ID` / `TELEGRAM_API_HASH`).
