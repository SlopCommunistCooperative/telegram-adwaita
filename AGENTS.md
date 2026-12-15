# AGENTS.md — Architectural Invariants & Agent Rules (Gnomogram / Telegram Adwaita v2)

Read this file first before modifying code. Full system architecture lives in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and timeline/scroll specifications live in [docs/TIMELINE_SPEC.md](docs/TIMELINE_SPEC.md).

## 1. Crate & Dependency Boundaries
- `tg-foundation`, `tg-transport`, `tg-storage`, `tg-core`, `tg-media`, and `tg-webapp` MUST NOT depend on `gtk4`, `libadwaita`, `gdk4`, `gsk4`, `webkit6`, or `glib` GObject macros.
- Only the top-level UI crate (`apps/gnomogram` / `tg-ui`, currently migrating from `src/`) may import GTK/Adwaita/WebKit crates.
- `tg-ui` MUST NOT import `tdlib_rs` functions or invoke TDLib RPCs directly. Every user intent goes through `UiCommand` to `SessionEngine`.
- Enforce boundary checks in CI: `cargo tree -p tg-core -i gtk4` MUST return empty.

## 2. State Ownership & Concurrency
- `SessionEngine` in `tg-core` is a single-writer actor (running on a dedicated core/Tokio runtime). Do not wrap domain entities in `Rc<RefCell<...>>` or `Arc<Mutex<...>>`.
- Cross-boundary data sent from `tg-core` to `tg-ui` MUST be immutable snapshots (`Arc<T>`), batched under frame-paced coalescing (4–8 ms).
- In `tg-ui` GObject wrappers (`GTimelineRow`, `GChatRow`), follow strict two-phase mutation:
  1. Mutate inner `Cell` / `RefCell<Arc<T>>` inside a short block and drop all borrows.
  2. Emit `notify` or call `gio::ListStore::splice` ONLY after every `Ref`/`RefMut` is dropped.
- Never block the GTK main thread with synchronous disk I/O, SQLite queries, media decoding/teardown, `JoinHandle::join()`, or `Child::wait()`.

## 3. Lifecycle & Async Cancellation
- Bare `glib::spawn_future_local` and `glib::timeout_add_local` are FORBIDDEN inside widgets and list cells.
- Recycled cells (`GtkListView` / `GtkGridView`) MUST register all async tasks, timers, signal handlers, and media decode tokens in `CellScope`, and call `cell_scope.clear()` as the first statement of `connect_unbind`.
- Chat-scoped UI components (composer drafts, pinned bar, bot commands, search, forum header) MUST bind async work to `ViewScope` keyed by `ViewportSession { chat_id, thread_id, epoch }`.
- Callbacks touching `webkit6::WebView` or top-level dialogs MUST capture `glib::WeakRef<T>`, never strong clones across `.await` points.

## 4. Timeline, Virtual Lists & Layout Stability
- Timeline items are stored strictly `Oldest (0) -> Newest (len - 1)`. Do not introduce reverse list wrappers (`ReversedListModel`).
- Every `gio::ListStore` entry in the timeline MUST map 1:1 to a visible row with height > 0. Media albums (`media_album_id != 0`) and date dividers MUST be coalesced in `tg-core::timeline`, never hidden via `visible = false` in GTK cells.
- Pagination triggers by item index in `connect_bind` (`position <= 15` / `position >= len - 15`), NOT by pixel thresholds on `GtkAdjustment`.
- Media cells MUST apply `PrecomputedMediaBox` `(width, height)` synchronously during `connect_bind` before async textures load; async texture arrival MUST NOT change row dimensions.

## 5. Panic-Free External Boundaries
- NEVER call `.unwrap()`, `.expect()`, `panic!()`, or `unreachable!()` on:
  - TDLib updates, entity lookups, timestamps, or optional fields;
  - `glib::WeakRef::upgrade()`;
  - `glib::Variant::get()` / D-Bus payloads;
  - `gsk::Snapshot::to_node()` (can return `None` on `0×0` allocation).

## 6. Verification Gate & Build Loop
- Every new state transition in `tg-core` (auth, chat list sorting, pagination, album grouping, optimistic send) MUST include a headless unit test using `MockTransport`.
- Keep individual `.rs` files focused and under ~600 lines; split state machines, protocol types, and widget layout (Blueprint `.blp`) into dedicated submodules rather than growing God-files.
- Do not migrate legacy `src/model/*`, `src/expressions.rs`, `chat_history/*`, or `message_row/*` as-is — treat them as quarantined donor code while rebuilding cleanly over `tg-core` + `gio::ListStore`.

```bash
# Headless workspace crate tests (fast, no GTK/display required)
cargo test --workspace --exclude telegram-adwaita

# Full Meson + Blueprint + Rust build (when working on the GTK shell)
meson setup _build -Dprofile=development
meson compile -C _build
cargo test --target-dir _build/src --bins
meson test -C _build
```
