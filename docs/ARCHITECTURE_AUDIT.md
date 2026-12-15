# Architecture Audit & Refactoring Roadmap

This document records the full-codebase architectural audit of `telegram-adwaita` (~75.6k Rust LoC across 167 `.rs` files + 57 `.blp` files) and organizes the cleanup into **PR-sized, contributor-friendly refactoring waves** aligned with [AGENTS.md](../AGENTS.md) and [docs/ARCHITECTURE.md](ARCHITECTURE.md).

---

## 1. Baseline Snapshot & Root Causes of Fragility

- **Single binary crate (`75,568` LoC, `1,734` `pub(crate)` items):** Every module can reach into every other module's internals; changing 1 file re-typechecks the entire crate.
- **TDLib leakage into UI (`266` `tdlib::functions::*` calls across `src/`, `200+` inside `src/ui/`):** UI widgets mutate server state directly, bypassing `src/model/` invariants (`own_deletions`, draft sync, caches).
- **5 upward/circular module dependencies:**
  1. `services -> ui`: `src/services/link_handler/router.rs` (`gtk::Window::list_toplevels()`, `find_descendant`, dialog construction, 50–300 ms polling sleeps), `src/services/automation.rs`, and `src/services/voice_recorder.rs` (`#[cfg(test)]` import of `ui::MessageVoiceNote`).
  2. `services -> application`: `src/services/tgs_renderer.rs` calling `application::autoplay_animations()`.
  3. `model -> services`: `src/model/chat.rs` & `client_state_session.rs` calling `services::file_verifier`.
  4. `model -> application / main`: `src/model/message.rs` calling `application::time_format_mode()` and `src/model/client*.rs` reading `crate::APPLICATION_OPTS.get().unwrap()`.
  5. `model <-> expressions` + runtime `thread_local!` cycle workarounds in `Application::setup_m4_hooks` (`src/application.rs:319-431`).
- **17 monolithic files over 1,000 LoC** mixing imperative GTK `.builder()` construction, `Cell`/`RefCell` flags, timers, and TDLib RPCs (led by `emoji_sticker_picker.rs` 2,144L, `chat_history.rs` 1,916L, `preferences/*` 10,112L total with zero `.blp` templates, `chat_info/*` 3,879L total with zero `.blp` templates, `chat_action_bar/*` 2,267L total, `inline_results_bar.rs` 1,424L, `media_viewer.rs` 1,396L).
- **Test coverage & E2E drift:** 29 of 31 files in `src/model/` have **0 unit tests**, and 19 of 26 headless E2E tests in `tests/e2e/run.py` are unwired because `src/services/automation.rs` only implements 10 of the 28 expected `auto-*` D-Bus actions.

---

## 2. Verified High-Priority Defects by Subsystem

### 2.1. Domain, `gio::ListModel` & Storage (`src/model/`, `third_party/tdlib-rs*`)
- **`O(N²)` `ChatList` & `-order` key collisions (`src/model/chat_list.rs:46, 109-116, 160-204`):**
  - Stores items in `BTreeMap<i64, ChatListItem>` keyed solely by `-order` (missing `chat_id` tie-breaker; equal orders overwrite each other).
  - `ListModelImpl::item(pos)` calls `iter().nth(pos)` (`O(N)` per lookup -> `O(N²)` in `GtkListView` and `SidebarSelection`).
  - `update_chat_position` (`None` branch, `:181-185`) inserts removed/hidden chats when `position.order == 0`, and always emits `remove` + `insert` even when rank is unchanged.
- **Dead file-download progress broadcast (`src/model/client_state_session.rs:495-496`):**
  - `.retain(|sender| sender.send(file.clone()).is_ok());` is commented out in `handle_file_update`, leaving `download_file_with_updates` callers (`document/mod.rs:205`) without progress updates.
- **Split-brain `Message` instances & unbounded RAM (`src/model/chat.rs:83, 191, 229, 518-525`):**
  - `Chat::last_message` is constructed outside `Chat.messages` (missing edit/content updates), `get_chat_history` overwrites live `Message` instances in `Chat.messages`, and neither `ClientStateSession` entity maps nor `Chat.messages` ever evict inactive data.
  - `BoxedMessageContent` GObject property getter clones the entire `tdlib::enums::MessageContent` tree on every `.content()` read (`src/model/message.rs:542`).
- **`ChatHistoryModel` signal leak (`src/model/chat_history_model.rs:97-114`):**
  - Connects `chat.connect_new_message` and `connect_deleted_message` without storing/disconnecting `SignalHandlerId`s in `dispose()`, leaking closures on every chat switch.
- **Panic hazards on out-of-order TDLib updates:**
  - `ClientManager::handle_update` (`src/model/client_manager.rs:253-258`) `.unwrap()`s `ClientStateSession` on `Update::NotificationGroup` (panics during auth/`get_me`).
  - `ClientView` (`src/ui/client_view.rs:87`) calls `panic!()` on `ClientStateLoggingOut`.
  - `ChatFolderList::handle_update` (`src/model/chat_folder_list.rs:221-238`) mutates indices while removing multiple folders.
  - `third_party/tdlib-rs/src/observer.rs` leaks `oneshot::Sender`s when request futures drop before response; `tdjson.rs:23` `.unwrap()`s `CString::new`.
- **SQLite `MessageArchive` gaps (`src/model/message_archive.rs`, `src/model/chat.rs:747`):**
  - `with_deleted_messages` does not filter by `forum_topic_id`, leaking deleted messages across forum topics; direct `tdlib::functions::delete_messages` in `message_row/mod.rs:430` bypasses `own_deletions`; worker thread is not joined on shutdown.

### 2.2. Linux Media, Cache & Blocking I/O (`src/services/`, `webm_animation.rs`, `player_stream.rs`)
- **Main-thread blocking stalls:**
  - `webm_animation.rs:850-890` spawns one OS thread per widget, calls `handle.join()` on the GTK main thread in `dispose()`/`replay()`, uses `async_channel::unbounded()`, and drops VP9 alpha in the `libvpx` path (`:280`).
  - `media_playback.rs:394`, `video_note.rs:610`, and `emoji_sticker_picker.rs:1583` use main-thread `gtk::MediaFile` (synchronous GStreamer teardown freezes UI) instead of off-thread `PlayerStream`.
  - `voice_recorder.rs:124, 144-270` spawns external `gst-launch-1.0` and blocks the UI thread in `cancel()` / `Drop` (`kill` + `wait` + `join`).
  - `web_app_storage.rs:240-269` (`bridge_dispatch.rs:274`) runs synchronous 5 MiB JSON read/write + `sync_all()` (`fsync`) on the GTK main thread with an unlocked shared `.json.tmp` file and plaintext `SecureStorage`.
- **Unprioritized downloads & fragmented caches:**
  - `ClientStateSession::download_file` uses a 16-slot FIFO semaphore at hardcoded priority `5` with **zero deduplication** and **zero offscreen cancellation**.
  - Uncoordinated caches (`texture_cache` 96 MiB + `TGS_CACHE` 72 MiB + FIFO `CustomEmojiCache` 4096 + `FileVerifierQueue::clear()` cliff), plus up to 36 independent VSync `add_tick_callback`s with blind atomic slot counters and no waiter queue.

### 2.3. Chat History Virtualization & Scroll (`chat_history.rs`, `message_row/*`)
- **5 `GtkListView` cell-recycling bugs:**
  1. `MessageVideo` has no `unbind()` (`message_row/mod.rs:815-817` only calls `pause_media()`), leaking `notify::content` + `MessageBubble` handlers and keeping live `PlayerStream` pipelines in `content_pool`.
  2. `MessageDocument::unbind()` (`document/mod.rs:142-240`) leaves `status_handler_id` attached to `GestureClick` and lacks a download generation guard.
  3. `MessageLocation::unbind()` (`location.rs:151-222`) leaks its 1-second live-location timer (`expire_source_id`).
  4. `ChatHistoryRow` (`chat_history_row.rs:229-234`) calls `pause_media()` instead of `unbind()` when swapping to `EventRow`.
  5. `MessageIndicators` (`indicators.rs:199-227`) has no `unbind()` path for its 3 `SignalGroup`s.
- **Scroll & history paging races:**
  - `is_loading_messages` resets to `false` right after `.await` (`chat_history.rs:380`) *before* GTK4's next layout frame updates `adj.upper()`, causing scroll jumps when prepending history.
  - `load_history_for_chat` and `jump_to_message` lack chat/topic generation guards across `.await`; `jump_to_message` cannot jump past 250 messages (no centered window fetch around `message_id`).
  - `flush_view_messages` (`chat_history.rs:1568-1601`) never clears `viewed_message_ids`, resending `view_messages` every 400 ms; `Content` and `ChatHistory` both call `open_chat`/`close_chat`.

### 2.4. Composer, Pickers, Multi-Account & Settings (`chat_action_bar/*`, `preferences/*`)
- **`ChatActionBar` chat-switch races:**
  - `set_chat` (`chat_action_bar/mod.rs:1166-1184`) calls `load_draft_message()` *before* `imp.chat.set(chat)`, resolving draft replies and sending `Typing` against `old_chat`.
  - `send_voice_recording` (`recording.rs:137-185`) awaits `recorder.stop()` without capturing `target_chat_id`, sending the voice note to the *new* chat if the user switched chats.
  - `send_text_message` / `edit_message` reset the *new* chat's composer if chat changed during `.await`.
  - `MessageEntry::set_formatted_text` (`message_entry.rs:241-248`) discards `entities`, stripping rich-text formatting from reloaded drafts; `spawn_save_draft_for_chat` drops `topic_id`; `show_emoji_chooser` drops `custom_emoji_id`.
- **Multi-account & Sidebar gaps:**
  - Notification clicks for non-active accounts are silently dropped (`client_manager_view.rs:180-196`); switching accounts destroys `ui::Session` via `AnimatedBin`.
  - Clicking a `model::User` in global search has an unfinished `// TODO` (`sidebar/search/mod.rs:463-471`) and never opens the chat; GSettings `"unread-badge-include-muted"` is never read.

---

## 3. Phased Refactoring Waves (Parallel Contributor Roadmap)

Each wave is incremental: the project builds and passes tests after every PR.

### Wave 0 — E2E & CI Safety Net (Good First Infrastructure PRs)
- [ ] Wire the 18 missing `auto-*` actions in `src/services/automation.rs` and 3 missing keys in `data/*.gschema.xml.in` so all 26 `tests/e2e/run.py` scenarios pass against `tests/e2e/fake-tdjson`.
- [ ] Run `meson test` (Clippy `-D warnings` + schema validation) and `xvfb-run` E2E suite in `.github/workflows/ci.yml`.
- [ ] Add headless unit-test fixtures for replaying TDLib `Update` sequences against domain state without a GTK display.

### Wave 1 — Break Layer Cycles & Extract Pure Crates (`tg-foundation`, `tg-tdlib`, `tg-storage`)
- [x] Convert `Cargo.toml` into a Cargo Workspace while keeping Meson output paths compatible.
- [x] Extract `crates/tg-foundation` (IDs, UTF-16 `FormattedText` span math, `link_handler/parser.rs`, 5-bit voice waveform codec, date/size formatters).
- [ ] Extract `crates/tg-tdlib` (request drop-cleanup/timeouts in `Observer` and NUL-byte sanitization in `tdjson::send` are landed in `third_party/tdlib-rs`; crate extraction to `crates/tg-tdlib` remains).
- [x] Extract `crates/tg-storage`: add schema migrations, `(chat_id, topic_id, message_id)` filtering, and graceful shutdown drain to `MessageArchive`; move `WebAppStorage` off the GTK main thread with per-bot file locking/atomic temp files and `libsecret` integration.
- [x] Remove `APPLICATION_OPTS` and `application::*` globals from `src/model/` and `src/services/`.

### Wave 2 — Clean Domain Engine & `O(1)` Reactive Models (`tg-domain`)
- [x] Replace `ChatList`'s `BTreeMap<i64, _>` with an `O(1)` indexed structure sorted by `(order, chat_id)`, fix `order == 0` removal, and emit in-place updates when rank does not change.
- [x] Unify `Message` identity (`last_message` + history cache), store immutable/CoW `Arc` payloads instead of cloning `BoxedMessageContent` on read, disconnect `ChatHistoryModel` signals in `dispose()`, and add windowed eviction for inactive chats.
- [x] Move the 200+ direct `tdlib::functions::*` calls out of `src/ui/` into typed domain services (messages, drafts, folders, privacy, stickers, bots, link resolver) and remove out-of-order `.unwrap()` panics.

### Wave 3 — Linux Media Pipeline & Resource Scheduler (`tg-media`)
- [x] Restore `Update::File` broadcast in `handle_file_update` and introduce a prioritized, single-flight, cancellable `ResourceLoader` (cancelling offscreen downloads on `unbind`).
- [x] Unify LRU caches (`TextureCache`, `TgsCache`, true-LRU `CustomEmojiCache`, LRU `FileVerifierQueue`) under a coordinated byte budget and off-thread `minithumbnail` decoding.
- [x] Replace per-widget WebM OS threads (and main-thread `join()`) + 36 TGS tick callbacks with a shared bounded `WebmWorkerPool` (with VP9 alpha) + `TgsWorkerPool` driven by one `GdkFrameClock` `AnimationScheduler` with a fair slot waiter queue.
- [x] Replace main-thread `gtk::MediaFile` usages (`MediaPlaybackService`, `MessageVideoNote`, GIF hover preview) with pooled off-thread `PlayerStream`s, and replace `gst-launch-1.0` subprocess `VoiceRecorder` with an in-process GStreamer pipeline.

### Wave 4 — Explicit `SessionContext` & `NavigationCoordinator`
- [x] Refactor `services/link_handler/router.rs` into a GTK-free `LinkResolver` returning `NavigationIntent` + a UI-side `NavigationCoordinator` (eliminating `list_toplevels()`, `find_descendant()`, `.ancestor()`, `setup_m4_hooks` `thread_local!`s, and polling sleeps).
- [x] Keep logged-in account sessions alive in a `gtk::Stack` on switch, route background-account notification clicks by switching active account first, handle `ClientStateLoggingOut` cleanly in `ClientView`, and wire `User` search click + `"unread-badge-include-muted"`.

### Wave 5 — `tg-ui-kit` (`CellScope`, `SettingBinding`) & UI Monolith Decomposition
- [x] Introduce `CellScope` / `RecyclableCell` RAII guard and fix all 5 `GtkListView` recycling leaks (`MessageVideo`, `MessageDocument`, `MessageLocation`, `ChatHistoryRow`, `MessageIndicators`) + unify the 7 duplicated thumbnail/download pipelines.
- [x] Split `ChatHistory` into modular submodules (`bars`, `loader`, `reversed_list_model`, `scroll`, `selection`) + bidirectional history windowing (`jump_to_message` to any age) + post-layout scroll anchoring + deduplicated `view_messages` tracker.
- [x] Extract target-guarded `chat_action_bar/{mod,drafts,bot,recording}.rs` + rich-text `MessageEntry` (preserving draft entities, `topic_id`, and `CustomEmoji`).
- [x] Split `EmojiStickerPicker` into modular submodules; virtualize `InlineResultsBar` (`GtkGridView`/`GtkListView`); make `MediaViewer` topic-aware; isolate `web_app_window/webkit_impl` behind `MiniAppHost`.
- [x] Decompose `preferences/*` (via `form_kit.rs` + per-section submodules) and `chat_info/*` (via `chat_info/window/*` + virtualized paged list tabs).
