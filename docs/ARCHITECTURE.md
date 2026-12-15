# Gnomogram / Telegram Adwaita v2 Architecture (Clean-Core Reboot)

Our strategy is a **Clean-Core Reboot with Donor Transplantation**: instead of endlessly chasing regressions on top of the legacy Paper Plane scaffold (`GObject` + `RefCell` + `GtkExpression`), we build a clean Cargo Workspace with a modern headless architecture while treating the existing `src/` tree as a donor of self-contained subsystems (TGS/WebM codecs, audio streaming, SQLite archive, link parser, Mini Apps protocol, icons, translations, and CSS).

Related specifications:
- [AGENTS.md](../AGENTS.md) — Hard architectural constitution and invariants for AI agents and contributors.
- [docs/TIMELINE_SPEC.md](TIMELINE_SPEC.md) — Detailed specification of the `tg-core::timeline` engine, pagination FSM, album coalescing, and `tg-ui` contract.

> **Current repository progress (already covered):**
> - The Cargo Workspace is initialized in [Cargo.toml](../Cargo.toml), with `crates/tg-foundation` (`link_parser`, `types`, `waveform`) and `crates/tg-storage` (`message_archive`, `web_app_storage`) already extracted.
> - Static resources (`data/`, `po/`, CSS, SVG icons, emoji font), the `web_app_bridge` protocol, `showcase` fixtures, and a `CellScope` prototype (`src/ui/session/content/message_row/cell_scope.rs`) are ready to migrate/adapt.
> - Next primary focus: building the headless core (`tg-transport`, `tg-core`, `tg-core::timeline`) and moving the UI shell onto thin `gio::ListStore` + `UiCommand`/`EngineEvent`.

---

## 1. Postmortem of the Legacy Architecture: What We Leave Behind

To avoid carrying Paper Plane's structural flaws into v2, we explicitly eliminate four root defects at the crate-topology level:

* **Domain entities wrapped inside `glib::Object` (`src/model/*`)**: Wrapping every `Chat`, `Message`, and `User` in a heavy GObject with dozens of `RefCell`s and `GtkExpression` chains (`src/expressions.rs`) turns any TDLib update into a synchronous cascade of `notify::*` and `items-changed` signals on the main thread, inviting re-entrant `BorrowMutError` panics.
* **State machine smeared across `model` and `ui`**: History loading, drafts, inline queries, and WebApp actions live half in `src/model/chat_history_model.rs` / `client_state_session.rs` and half directly inside widgets (`chat_history/loader.rs`, `chat_action_bar/drafts.rs`, `webkit_impl/tdlib_actions.rs`).
* **Pixel-based pagination and `ReversedListModel`**: Driving history loading and scroll anchoring via `GtkAdjustment` (`upper`, `value`) in `chat_history/scroll.rs` over a mirrored `reversed_list_model.rs` creates a feedback loop with `GtkListView`'s virtual height estimator, causing infinite scroll oscillations.
* **Album collapsing and zero-height hidden rows inside the UI**: When a `gio::ListModel` holds 10 separate messages belonging to one media album (`media_album_id`), the first renders a mosaic in `message_row/album.rs` while the other 9 collapse to 0 px height. The average item height in `GtkListItemManager` jumps wildly on every `bind`/`unbind` at the viewport edge.

---

## 2. Target Architecture: Headless Actor Core + Thin GTK4 Shell

v2 enforces a strict split between a **pure Rust headless core with zero `gtk4`/`glib` dependencies** and a **thin GTK4 / Libadwaita projection shell**. Data flow is strictly unidirectional:
`TDLib -> Core Actor -> Coalesced Diff -> GTK ListStore / Widgets -> UiCommand -> Core Actor`.

```text
┌───────────────────────────────────────────────────────────────────────────┐
│                      UI Thread (glib::MainContext)                        │
│                                                                           │
│  ┌──────────────────┐   Immutable Arc<Snapshot>   ┌────────────────────┐  │
│  │ gio::ListStore   │ ──────────────────────────► │ GTK4 / Adw Widgets │  │
│  │ (GChatRow,       │    + Index-based scroll_to  │ + CellScope /      │  │
│  │  GTimelineRow)   │                             │   ViewScope        │  │
│  └────────▲─────────┘                             └─────────┬──────────┘  │
│           │ Apply Batch Diffs (4–8 ms frame coalescing)     │ UiCommand   │
└───────────┼─────────────────────────────────────────────────┼─────────────┘
            │ async_channel<EngineEvent>                      │ mpsc<UiCommand>
┌───────────┼─────────────────────────────────────────────────▼─────────────┐
│           │          Backend Runtime (Tokio / Core Thread)                │
│  ┌────────┴────────────────────────────────────────────────────────────┐  │
│  │                 SessionEngine (Single-Writer Actor)                 │  │
│  │  • Auth FSM          • Normalized Entity Store (Arc COW)            │  │
│  │  • ChatList BTree    • Timeline & Pagination FSM (Album Coalescer)  │  │
│  │  • Download Manager  • Draft / Action / Notification Coordinator    │  │
│  └────────▲─────────────────────────────────────────────────┬──────────┘  │
│           │ Typed Updates / RPC Responses                   │ RPC Calls   │
│  ┌────────┴─────────────────────┐    ┌──────────────────────▼──────────┐  │
│  │ tg-transport                 │    │ tg-media & tg-storage           │  │
│  │ • TdlibFfiTransport (live)   │    │ • Bounded LIFO Decode Pools     │  │
│  │ • MockTransport (test/bench) │    │   (TGS, WebM VP9A, Blurhash)    │  │
│  └──────────────────────────────┘    │ • SQLite Archive & WebApp KV    │  │
│                                      └─────────────────────────────────┘  │
└───────────────────────────────────────────────────────────────────────────┘
```

### Core Execution Properties

1. **Single-Writer Actor (`SessionEngine`) instead of a web of `RefCell` and `RwLock`**:
   All domain state for an account is owned by a single async actor (`SessionEngine`) running a `tokio::select!` loop over TDLib updates, RPC responses, and UI `UiCommand`s. Because there is exactly one writer, internal mutexes are unnecessary and concurrent mutation races between history and chat list are eliminated by the message queue itself.
2. **Copy-on-Write snapshots (`Arc<T>`)**:
   Data crosses into the GTK thread as immutable structs: `Arc<ChatSummary>`, `Arc<TimelineEntry>`, `Arc<UserSummary>`. On partial updates (e.g., `UpdateMessageInteractionInfo`), the core clones the pointer or mutates via `Arc::make_mut` and sends a new `Arc` to the UI. Widgets read fields lock-free.
3. **Frame-Paced Update Coalescing (4–8 ms batching)**:
   On cold start or wake from sleep, TDLib can emit hundreds of updates within a few milliseconds. `SessionEngine` accumulates mutations over a short batching window (`4–8 ms` or until `try_recv` drains the queue) and dispatches a single `EngineEventBatch` to GTK. Instead of 300 redraws, `GtkListView` executes one atomic `splice`.
4. **Bounded LIFO Media Worker Pools with Cancellation Tokens**:
   Lottie/TGS rasterization, VP8/VP9+Alpha (WebM) decoding, thumbnail generation, and waveform calculation run in bounded thread pools with **LIFO (stack)** scheduling and `CancellationToken`. During fast scrolling, the stickers and media the user stops on decode first, while off-screen tasks are cancelled during cell `unbind` before decoding even begins.

---

## 3. Cargo Workspace Topology & Compilation Boundaries

Splitting the monolith into 7 focused crates forms a strict Directed Acyclic Graph (DAG). Exact boundaries may adjust slightly as features like VoIP calls or multi-account evolve, but one rule never bends: **`gtk4`, `libadwaita`, and `webkit6` are allowed only in the top-level UI crate**.

| Crate | Status | GUI Dependencies | Responsibility | Testability |
| :--- | :--- | :--- | :--- | :--- |
| `crates/tg-foundation` | In progress (extracted) | None (`std`, `serde`, `url`) | Strict ID newtypes (`ChatId`, `MessageId`, `ThreadId`, `FileId`), TDLib UTF-16 offset to UTF-8 span converter, `t.me`/`tg://` link parser, audio waveform math. | Instant unit tests (`< 0.5 s`) |
| `crates/tg-transport` | Planned | None (`tokio`, `tdlib-rs`) | `TdTransport` trait: `request_id -> oneshot` correlation, `Update` stream, live TDLib FFI adapter, and deterministic `MockTransport` for automated tests. | Scenario tests & update-storm fuzzing |
| `crates/tg-storage` | Extracted | None (`rusqlite`) | Local SQLite archive for deleted/edited messages, Mini Apps `DeviceStorage`/`SecureStorage`, local settings cache. | Integration tests on in-memory SQLite |
| `crates/tg-core` | Planned | None (`tokio`, `tg-*`) | `SessionEngine`, auth FSM, normalized entity store, `ChatList` sorting, timeline & pagination engine, file download orchestrator. | Full business-logic coverage without X11/Wayland |
| `crates/tg-media` | Planned | None (`gstreamer`, `vpx`, `tlottie`) | WebM demuxer, VP8/VP9+Alpha decoder to raw `RgbaFrame`, TGS rasterizer, GStreamer audio/video streaming, and voice recording. | Headless tests on reference `.webm`/`.tgs` fixtures |
| `crates/tg-webapp` | Planned | None (`serde_json`) | `Telegram.WebApp` bridge protocol, event serialization, theme token mapping, Mini App button & popup state machines. | Unit tests of the JSON protocol contract |
| `apps/gnomogram` (`tg-ui`) | Migrating from `src/` | `gtk4`, `libadwaita`, `webkit6` | Thin `gio::ListStore` row wrappers, `.blp` templates, timeline widgets, `CellScope`/`ViewScope`, `gdk::MemoryTexture` integration, tray/portals. | Screenshot & UI tests on top of `MockTransport` |

### Core Contract Between `tg-ui` and `tg-core`

```rust
// crates/tg-foundation/src/ids.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChatId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MessageId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ThreadId(pub i64); // Forum topic / Saved Messages topic

// crates/tg-core/src/protocol.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportSession {
    pub chat_id: ChatId,
    pub thread_id: Option<ThreadId>,
    pub epoch: u64, // Monotonically incremented on every chat switch or message jump
}

pub enum UiCommand {
    OpenTimeline { session: ViewportSession, anchor: TimelineAnchor },
    CloseTimeline { session: ViewportSession },
    LoadOlder { session: ViewportSession },
    LoadNewer { session: ViewportSession },
    JumpToMessage { session: ViewportSession, target: MessageId },
    JumpToLiveTail { session: ViewportSession },
    MarkVisibleRead { session: ViewportSession, max_msg_id: MessageId },
    SendText { session: ViewportSession, text: String, reply_to: Option<MessageId> },
    SetFilePriority { file_id: i32, priority: u8, cancel_on_drop: bool },
}

pub enum EngineEvent {
    AuthChanged(AuthStateSnapshot),
    ChatListDiff { list_kind: ChatListKind, ops: Vec<ListDiffOp<Arc<ChatRowSnapshot>>> },
    TimelineDiff {
        session: ViewportSession,
        ops: Vec<ListDiffOp<Arc<TimelineEntry>>>,
        scroll_directive: Option<ScrollDirective>,
    },
    FileProgress { file_id: i32, local_path: Option<PathBuf>, downloaded: u64, total: u64 },
}

pub enum ListDiffOp<T> {
    Splice { pos: u32, remove: u32, add: Vec<T> },
    Update { pos: u32, item: T },
}

pub enum ScrollDirective {
    AlignToIndex { index: u32, highlight: bool },
    StickToBottomIfPinned,
}
```

> **Cross-thread `epoch` check**: Every chat open, topic switch, or jump to date/reply increments `ViewportSession::epoch`. If the UI is already on `epoch = 42`, any late `TimelineDiff` or RPC response carrying `epoch = 41` is dropped in one check: `if diff.session != current_session { return; }`.

---

## 4. Timeline Engine & UI Shell Contract

Detailed invariants for `tg-core::timeline` (two-edge pagination FSM, `MediaAlbum` coalescing, `250–320` sliding window trimming, seamless `UpdateMessageSendSucceeded`) and the `tg-ui` shell (`gio::ListStore`, `GTimelineRowImp`, index-based pagination, `PrecomputedMediaBox`, `CellScope`/`ViewScope`) live in **[docs/TIMELINE_SPEC.md](TIMELINE_SPEC.md)**.

---

## 5. Donor Migration Matrix

| Donor Module in Current Repo | Verdict | Target Destination & Changes |
| :--- | :--- | :--- |
| `crates/tg-foundation/*` | **Already extracted — expand** | Add strict newtype IDs (`ChatId`, `MessageId`, `ThreadId`, `FileId`) and a UTF-16 → UTF-8 span converter. |
| `crates/tg-storage/*` | **Already extracted** | Wire directly into `SessionEngine` (`message_archive.rs`, `web_app_storage.rs`). |
| `data/*`, `po/*`, `meson.build`, `build.rs` | **Direct carry-over** | Keep all `tg-*` SVG icons, `telegram-emoji.ttf`, `style.css`, GSettings schemas, and `.po` localizations intact. |
| `src/services/tgs_renderer.rs`, `webm_demux.rs`, `webm_animation.rs`, `file_verifier.rs` | **Extract into crate** | Move to `crates/tg-media`: decouple `gdk::Texture` output, add LIFO worker pool with `CancellationToken`. |
| `src/services/media_playback.rs`, `voice_recorder.rs`, `player_stream.rs` | **Extract into crate** | Move to `crates/tg-media::audio`; drive chunk sources via messages from `tg-core::downloads`. |
| `src/showcase/transport.rs`, `fixtures.rs`, `assets.rs` | **Move to test harness** | Power `tg-transport::mock` and a separate `bins/tg-showcase` binary (keeping release builds lean). |
| `src/ui/session/content/web_app_bridge/*` + `web_app_window/*` | **Split into 2 layers** | Pure `web_app_bridge` protocol moves to `crates/tg-webapp`; `webkit_impl` stays in `tg-ui`, replacing `tdlib_actions.rs` with `UiCommand` + `WeakRef<WebView>`. |
| `src/ui/components/emoji_sticker_picker/*` & `src/ui/session/preferences/*` | **Adapt bindings** | Keep visual layouts and `form_kit.rs` in `tg-ui`, switching from mutable GObject models to immutable snapshots and `UiCommand`. |
| `src/model/*`, `src/expressions.rs`, `chat_history/*`, `message_row/*` | **Quarantine & rewrite** | Do not migrate. Rebuild cleanly on top of `tg-core` (`SessionEngine`, `Timeline`) and thin `gio::ListStore`. |

---

## 6. Phased Reboot Plan (Vertical Slices)

Work proceeds in vertical slices so every phase finishes with a compiling binary and green headless tests:

1. **Phase 0 — Workspace Skeleton & Transport Harness (partially covered)**
   * Initialize the Cargo Workspace crates (`tg-foundation` and `tg-storage` are already extracted; `data/` and `po/` stay intact).
   * Implement the `TdTransport` trait: live `TdlibFfiTransport` and deterministic `MockTransport` backed by donor fixtures.
   * Enforce CI boundary check (`cargo tree -p tg-core -i gtk4` must return empty).
2. **Phase 1 — Authentication, Entity Store & Chat List**
   * Implement `SessionEngine`, auth FSM (phone, QR, 2FA), and sorted `ChatList` over `BTreeSet<(i64, ChatId)>` emitting minimal `ListDiffOp`s.
   * Thin `adw::ApplicationWindow` with login flow and chat sidebar over `gio::ListStore` + `ChatFolder` filters.
3. **Phase 2 — Reference Timeline & Pagination Stress Suite**
   * Implement `tg-core::timeline` (chronological buffer, `MediaAlbum` coalescing, date dividers, TDLib short-batch refill loop, 300-item sliding window, seamless `UpdateMessageSendSucceeded`).
   * Write headless stress tests on `MockTransport`: 50 rapid chat switches, 500 batched message inserts, and bidirectional older/newer pagination.
   * Wire `GtkListView` with index-based `pos <= 15` triggers, synchronous `PrecomputedMediaBox`, and core row types (text, reply, photo, album, service event). **Acceptance gate**: zero `upper`/`value` oscillations and zero panics at any scroll velocity.
4. **Phase 3 — `tg-media` Transplantation & Interactive Cells**
   * Migrate texture cache, TGS rasterizer, WebM VP9-Alpha decoder, custom emoji, voice notes, and video notes onto LIFO queues + `CellScope`.
   * Add reactions, polls, inline keyboards, context menus, and `media_viewer`.
5. **Phase 4 — Composer, Bots, Forums & Mini Apps**
   * Build the bottom composer (`MessageEntry`, drafts via `ViewScope`, editing, file attachments, voice recording, `emoji_sticker_picker`, inline bots).
   * Add forum topics (`ThreadId` in `ViewportSession`), chat profile (`chat_info`), migrate `preferences/` (`form_kit`), and wire `webkit6` Mini Apps on top of `crates/tg-webapp`.
