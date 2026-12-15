# Telegram Adwaita Architecture (Rust + GTK 4 / Libadwaita + TDLib on Linux)

`telegram-adwaita` is a native Linux Telegram client built on **Rust**, **GTK 4 (`0.11`)**, **Libadwaita (`0.9` / 1.8+)**, **Blueprint (`.blp`)**, and **TDLib (`1.8.61+`)**.

Rather than copying mobile or cross-platform client architectures 1-to-1, our design leans directly on the strengths of the Linux / GNOME stack and TDLib:
- **TDLib owns protocol & primary persistence:** Unlike raw MTProto clients that must maintain their own full relational cache, `libtdjson` already manages MTProto connections, encryption, file chunks, and its internal SQLite database in C++ actor threads. Our Rust layer never duplicates TDLib's database — local Rust SQLite (`rusqlite` WAL) is used strictly for client-side value-add that TDLib deletes or omits (deleted-message retention, edit history).
- **`glib::MainContext` owns single-threaded UI reactivity (zero `tokio`):** All GObject models, `gio::ListModel` adapters, and GTK widgets live on the GTK main thread via `glib::spawn_future_local` (`utils::spawn`), eliminating `Arc<Mutex<...>>` contention in UI code while background CPU/disk/media work runs on dedicated worker pools connected via `async-channel`.
- **Native Linux GPU & media pipeline:** GTK 4 GSK (Vulkan / NGL) scene-graph rendering, `GdkFrameClock` VSync animation scheduling, zero-copy hardware video via GStreamer `gtk4paintablesink` (Wayland DMABuf), PipeWire audio capture, `libshumate` maps, and isolated WebKitGTK 6.0 (`webkit6`) processes for Telegram Mini Apps.

For mandatory coding invariants enforced on every PR and AI assistant session, see [AGENTS.md](../AGENTS.md). For active technical debt and refactoring waves, see [docs/ARCHITECTURE_AUDIT.md](ARCHITECTURE_AUDIT.md).

---

## 1. Layered Architecture & Target Workspace Boundaries

Dependencies flow **strictly top-down**. Lower layers must never import higher layers or reach into GTK widget trees.

```mermaid
flowchart TD
    subgraph AppLayer["5. Application & Shell (src/main.rs, src/application.rs, src/ui/window.rs)"]
        App["GApplication, CLI, D-Bus Notifications, Multi-Account Window, NavigationCoordinator"]
    end

    subgraph UILayer["4. Libadwaita Feature Views & UI Kit (src/ui/* -> tg-ui-kit + feature modules)"]
        Views["Blueprint (.blp) CompositeTemplates + Focused Controllers (<600 LoC)"]
        Cells["Virtualized GtkListView / GtkGridView Cells (strict bind / unbind CellScope)"]
        Forms["Declarative AdwPreferences / Form Bindings (SettingBinding)"]
    end

    subgraph ServiceLayer["3. Linux Media, Resource & Routing Services (src/services/* -> tg-media)"]
        Res["Prioritized & Cancellable ResourceLoader + Byte-Bounded TextureCache LRU"]
        Anim["VSync AnimationScheduler + TgsWorkerPool (tlottie) + WebmWorkerPool (libvpx)"]
        AV["Pooled GStreamer PlayerStream (DMABuf) + PipeWire/GStreamer VoiceRecorder"]
        Nav["Pure LinkResolver (returns typed NavigationIntent, zero GTK widgets)"]
    end

    subgraph DomainLayer["2. Domain & Session Engine (src/model/* -> tg-domain)"]
        Mgr["ClientManager -> Client -> Auth State Machine & ClientStateSession"]
        Store["Normalized Entity Store (single Message identity, windowed eviction, O(1) OrderedChatList)"]
        Cmds["Typed Domain Commands (sole owner of tdlib::functions::* RPCs)"]
    end

    subgraph InfraLayer["1. Transport, Add-on Storage & Foundation (tg-tdlib, tg-storage, tg-foundation)"]
        TD["Patched tdlib-rs FFI + Dedicated Receive Thread + Request Observer"]
        SQL["Async SQLite WAL Worker (MessageArchive) + Locked Async WebAppStorage"]
        Pure["Pure Foundation: IDs, UTF-16 Rich-Text Spans, Link Parser, Waveform DSP, Formatting"]
    end

    AppLayer --> UILayer
    UILayer --> ServiceLayer
    UILayer --> DomainLayer
    ServiceLayer --> DomainLayer
    DomainLayer --> InfraLayer
    ServiceLayer --> Pure
```

### Target Cargo Workspace Split
As the refactoring waves in [ARCHITECTURE_AUDIT.md](ARCHITECTURE_AUDIT.md) progress, the monolithic binary crate is transitioning into a clean **6-crate Cargo Workspace** so the Rust compiler enforces layer boundaries automatically:
1. **`crates/tg-foundation`** — Pure Rust types (`ChatId`, `UserId`, `MessageId`), UTF-16 ↔ UTF-8 `FormattedText` span math, URL/deep-link parser (`link_handler/parser.rs`), 5-bit voice waveform DSP, and date/size helpers. *Zero GTK, zero TDLib RPC.*
2. **`crates/tg-tdlib`** — Patched `tdlib-rs` wrapper (`third_party/tdlib-rs*`), dedicated `td_receive` OS thread, NUL-safe JSON FFI, and request/response correlation with drop cleanup. *Zero GTK.*
3. **`crates/tg-storage`** — Single-writer SQLite WAL worker (`message_archive.rs` with schema migrations and `(chat_id, topic_id, message_id)` indexing) and locked async Mini App storage (`web_app_storage.rs` + Secret Service). *Zero GTK.*
4. **`crates/tg-domain`** — Normalized per-account session store, auth state machine, `O(1)` `(order, chat_id)` chat lists, windowed message history, and typed domain services (messages, drafts, chats, folders, stickers, privacy, bots, link resolution). *Sole consumer of `tdlib::functions::*`; zero `gtk`/`adw` widget dependencies.*
5. **`crates/tg-media`** — Prioritized/cancellable TDLib file loader, byte-bounded `TextureCache` LRU, `TgsWorkerPool`, `WebmWorkerPool`, `GdkFrameClock` `AnimationScheduler` with fair slot queueing, pooled off-thread GStreamer `PlayerStream`, and in-process GStreamer `VoiceRecorder`.
6. **`telegram-adwaita` (`src/`)** — `tg-ui-kit` primitives (`CellScope`, `SettingBinding`, `RichTextBuffer`, `Avatar`, `Sticker`) + Blueprint-backed Libadwaita feature views (`login`, `sidebar`, `content`, `preferences`, `web_app_window`) + `NavigationCoordinator` and `GApplication` shell.

---

## 2. Threading & Concurrency Model

| Thread / Pool | Responsibility | Allowed Blocking / Sync Work | Communication to UI |
|---|---|---|---|
| **GTK Main Thread (`glib::MainContext`)** | Widget layout/paint, GSK scene graph, `gio::ListModel` mutations, local `async` orchestration (`utils::spawn`) | **NONE** (must stay < 8 ms/frame for 120 FPS) | Direct local ownership (`Rc`, `Cell`, `RefCell`, GObject signals) |
| **TDLib Receive Thread (`tdlib-receive`)** | Blocking `tdlib::receive_timeout(0.15)` loop + JSON deserialization | `td_receive` C++ FFI wait | `async_channel::Sender<(Update, ClientId)>` |
| **SQLite Archive Worker (`message-archive`)** | Owns `rusqlite::Connection` (WAL mode) for deleted/edited message history | Transactional disk reads/writes | `mpsc` job queue in, `async_channel::bounded(1)` out |
| **TGS & WebM Worker Pools** | `flate2` + `tlottie` rasterization and `matroska` + `libvpx` VP9+alpha frame decoding | Bounded CPU rasterization (backpressured queues) | Bounded `async_channel` delivering RGBA buffers -> `gdk::MemoryTexture` |
| **GStreamer Player Threads (`PlayerStream`)** | Per-stream `playbin3` + `gtk4paintablesink` state transitions and teardown | GStreamer `Null`/`Paused`/`Playing` transitions | `gdk::Paintable` (DMABuf / GL texture) + `async_channel` events |
| **GIO Blocking Pool (`gio::spawn_blocking`)** | One-shot image/minithumbnail decoding (`image` crate), file existence batches, WebApp storage I/O | Short-lived disk I/O & image decode | `Future` awaited on `glib::MainContext` |

---

## 3. Core Engineering Patterns

### 3.1. Explicit Context & `NavigationCoordinator` (No Tree Scraping)
- Each logged-in account has a `ClientStateSession` (evolving into `AccountContext`) holding its domain state, settings, and media loader.
- Multi-account switching keeps active account views alive in a `gtk::Stack` keyed by `ClientId` rather than destroying and rebuilding `ui::Session` on switch.
- Deep links (`t.me/...`, `tg://...`), notification clicks (`app.select-chat`), search activations, and bot hooks resolve to a typed `NavigationIntent` executed by a window-level `NavigationCoordinator` — never by scraping `gtk::Window::list_toplevels()` or calling `.ancestor(ui::Session::static_type())`.

### 3.2. Virtualized Lists & Strict Cell Recycling (`GtkListView` / `GtkGridView`)
Dense surfaces (chat list, chat history, sticker/emoji/GIF grids, inline bot results, shared media/members tabs) **must** use `GtkListView` or `GtkGridView` backed by an `O(1)` `gio::ListModel`:
1. **`setup`**: Construct the Blueprint widget skeleton once; attach reusable `SignalGroup`s or a `CellScope`.
2. **`bind`**: Bind the item, register timers/downloads/handlers against the cell's active scope/generation.
3. **`unbind` & `dispose`**: Detach **every** signal handler, `SignalGroup` target, `SourceId` timer, `ExpressionWatch`, active `PlayerStream`, and offscreen download generation.
4. **Scroll anchoring**: `GtkListView` measures new rows asynchronously on the next frame tick; scroll compensation (`ScrollAnchor`) must settle against layout updates rather than synchronous post-`.await` booleans.

### 3.3. Target-Guarded Async Mutations
Any async UI action (sending text/voice, saving/loading drafts, loading older messages, editing, fetching bot commands, inline queries) must bind to an explicit immutable target:
```rust
let target = ComposerTarget { chat_id, topic_id, generation };
utils::spawn(clone!(#[weak] controller, async move {
    let result = domain_call(target, payload).await;
    if controller.current_target() != Some(target) {
        return; // User switched chat/topic while awaiting — do not touch current UI!
    }
    controller.apply_result(result);
}));
```

### 3.4. Pure Logic Core + Thin `.blp` View (Reference Pattern)
Keep individual files under **500–600 lines** by separating pure state machines and protocol logic from GTK widget glue:
- **Reference examples already in the tree:**
  - [src/services/link_handler/parser.rs](../src/services/link_handler/parser.rs) — 100% pure Rust URL/deep-link parser with comprehensive `#[test]` coverage and zero GTK/TDLib imports.
  - [src/ui/session/content/web_app_bridge/](../src/ui/session/content/web_app_bridge/) — pure protocol, theme palette, popup validation, and URL sanitization modules unit-tested independently from the WebKitGTK window in `web_app_window/`.
  - `SelectionState` & `compute_bulk_delete_mode` in [src/ui/session/content/chat_history.rs](../src/ui/session/content/chat_history.rs) — pure state machine unit-tested without spinning up a GTK display.
- **For Settings & Info dialogs (`preferences/`, `chat_info/`):** Use declarative `.blp` templates + reusable `SettingBinding<T>` helpers (encapsulating initial load, `sensitive(false)` in flight, feedback-loop guard, rollback on TDLib error, and `adw::Toast` reporting) instead of hand-building hundreds of imperative rows per file.

---

## 4. Build Pipeline & Testing Tiers

1. **Meson + Blueprint + Cargo (`meson compile -C _build`)**:
   - `blueprint-compiler` compiles `.blp` templates into `.ui` XML packed into GResources (`/io/github/mrcook1e/TelegramAdwaita/...`).
   - Meson compiles GSettings schemas (`data/*.gschema.xml.in`), `gettext` catalogs (`po/`), and generates `src/config.rs`, then invokes Cargo and stages `libtdjson.so*` beside the binary.
2. **Fast Unit Tests (`cargo test --target-dir _build/src --bins`)**:
   - Exercises pure domain logic, parsers, archive SQLite operations, layout math, and state machines in milliseconds without a display server.
3. **Headless Deterministic E2E (`tests/e2e/` + `fake-tdjson`)**:
   - `tests/e2e/fake-tdjson` implements the `libtdjson` C ABI against scripted JSON scenarios (`tests/e2e/scenarios/*.json`) with failure injection and `requests.jsonl` verification, driven headlessly via D-Bus actions under Xvfb/Wayland.
4. **Visual Showcase (`--capture-showcase`)**:
   - Feature-gated (`--features showcase`) snapshot generator verifying Light/Dark/High-Contrast Libadwaita rendering, custom GSK `snapshot()` nodes, and TGS/CSS regressions.
