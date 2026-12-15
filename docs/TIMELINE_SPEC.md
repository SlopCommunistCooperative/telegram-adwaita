# Timeline & Pagination Engine Specification (`tg-core::timeline` + `tg-ui`)

This document specifies the structural solution to scroll oscillations, duplicate messages, TDLib local-cache short reads, collapsed media albums, and layout jumps during message sending.

See [docs/ARCHITECTURE.md](ARCHITECTURE.md) for the overall system design and [AGENTS.md](../AGENTS.md) for mandatory engineering invariants.

---

## 1. Core Invariant: "1 Model Entry == 1 Visible Row With Height > 0"

Messages are stored in `tg-core` **strictly in natural chronological order (top to bottom: oldest `0` to newest `len - 1`)**. No `ReversedListModel` exists.

The primary rule for building `Vec<Arc<TimelineEntry>>`: **media album grouping and date/unread divider insertion happen inside `tg-core` before any diff is emitted to the UI**:

```rust
pub enum TimelineEntry {
    DateDivider {
        key: EntryKey,
        date_label: Arc<str>,
    },
    UnreadDivider {
        key: EntryKey,
        unread_count: u32,
    },
    SingleMessage {
        key: EntryKey,
        msg: Arc<MessageSnapshot>,
        layout: PrecomputedMediaBox, // Synchronous w x h computed from TDLib metadata
    },
    MediaAlbum {
        key: EntryKey,
        album_id: i64,
        items: Arc<[AlbumItemSnapshot]>, // 2 to 10 items combined into one mosaic
        mosaic_geometry: MosaicLayout,   // Precomputed cell rects and total block height
        caption: Option<FormattedSpans>,
    },
    ServiceEvent {
        key: EntryKey,
        text: Arc<str>,
    },
}
```

Because all 2–10 messages of an album are aggregated into a **single** `TimelineEntry::MediaAlbum` with a precomputed `MosaicLayout`, `GtkListView` never receives "empty" `0 px` collapsed rows. Item height variance drops drastically, stopping `GtkListItemManager`'s `upper` estimate from swinging by thousands of pixels.

---

## 2. Two-Edge Pagination State Machine (Two-Edge FSM)

A timeline operates in one of two tail modes and maintains independent states for its older (top) and newer (bottom) edges:

* **`TailMode::Live`** — The window is anchored to the live tail; incoming `UpdateNewMessage` events append directly to the end (or merge into the trailing `MediaAlbum` when `media_album_id` matches).
* **`TailMode::Detached`** — The user jumped via a reply/search 2,000 messages back or scrolled deep into history; incoming messages increment the "Jump to Bottom" badge without mutating the current window.

```text
EdgeState (tracked independently for older_edge and newer_edge):
  ┌──────┐   LoadOlder / LoadNewer    ┌─────────────────────────┐
  │ Idle │ ─────────────────────────► │ Loading {               │
  └──▲───┘                            │   epoch, anchor_msg_id, │
     │       Batch >= MIN_BATCH (30)  │   accumulated_raw       │
     └─────────────────────────────── │ }                       │
                                      └────────────┬────────────┘
                                                   │ TDLib returns 0 messages
                                                   ▼
                                            ┌───────────┐
                                            │ Exhausted │
                                            └───────────┘
```

### 2.1. Protection Against TDLib Local-Cache Short Reads

Calling `getChatHistory(chat_id, from_message_id, offset = 0, limit = 50, only_local = false)` often returns only 1–3 messages from TDLib's local SQLite cache first, requiring a follow-up request from the last returned `id` to fetch from the network.
- The `tg-core` actor loops internally while in `Loading` until it accumulates at least `MIN_BATCH = 30` messages (or TDLib returns an empty list, transitioning to `Exhausted`).
- If the boundary message of the batch has `media_album_id != 0`, the actor reads up to 9 additional messages so an album is never split across two pages.
- The UI receives **exactly one** `ListDiffOp::Splice`.

### 2.2. Seamless Optimistic Send Replacement (`UpdateMessageSendSucceeded`)

When the user sends a message, TDLib assigns a temporary local `old_message_id` and later emits `UpdateMessageSendSucceeded { old_message_id, message }` upon server acknowledgement.
- Instead of deleting the old row and inserting a new one, `Timeline` preserves the stable `EntryKey` (bound to the local send slot).
- It updates the `HashMap<MessageId, EntryKey>` index and emits `ListDiffOp::Update { pos, item }`.
- The `GtkListView` widget updates the delivery checkmark in place without re-creating the row or nudging scroll position.

### 2.3. Sliding Window Memory Trimming

The active window inside `gio::ListStore` is capped at **250–320 entries**:
- If the user scrolls upward and a `LoadOlder` batch pushes the count past `320`, `Timeline` trims the bottom `100` entries (`Splice { pos: 220, remove: 100, add: [] }`) and switches `TailMode` from `Live` to `Detached` (`newer_edge = EdgeState::Idle`).
- Trimming entries **below** the visible viewport never disturbs `GtkListView`'s scroll anchor, keeps RAM flat, and prevents unmeasured off-screen rows from inflating `upper` estimation error.

### 2.4. `ViewportSession::epoch` Fencing

Every chat open, forum topic switch (`ThreadId`), or jump to date/reply increments `ViewportSession::epoch`. Any late `TimelineDiff` or RPC response carrying a stale `epoch` is discarded via `if diff.session != current_session { return; }`.

---

## 3. GTK4 / Libadwaita UI Shell Contract (`tg-ui`)

### 3.1. Replacing Custom Rust `ListModel`s With Native `gio::ListStore`

Instead of custom `ListModelImpl` structs backed by `RefCell<Vec<...>>`, the UI uses GLib's standard **`gio::ListStore`** (backed by a balanced C `GSequence` tree) with a minimal GObject row wrapper:

```rust
// GTimelineRow contains zero business logic and no TDLib Client references:
pub struct GTimelineRowImp {
    pub key: Cell<EntryKey>,
    pub entry: RefCell<Arc<TimelineEntry>>,
    pub revision: Cell<u64>, // Single GObject property for targeted cell rebinding
}
```

When a `TimelineDiff` arrives on the `EngineEvent` channel:
* For `ListDiffOp::Update { pos, item }`, call `row.replace_entry(item)`: swap the `Arc` inside a tight scope, drop `RefMut` immediately, and only then bump `revision` (`notify("revision")`).
* For `ListDiffOp::Splice { pos, remove, add }`, build the new `GTimelineRow` slice and call `list_store.splice(pos, remove, &new_rows)`. Because item storage lives in C `GSequence`, re-entrant `BorrowMutError` panics when `GtkListView` synchronously inspects the model during `items-changed` are impossible by construction.

### 3.2. Index-Based Navigation & Pagination Without Pixel Math (GTK 4.14+)

No `new_upper - old_upper` arithmetic or manual `vadjustment.set_value()` compensation is needed during pagination:

1. **Index-based pagination trigger in `SignalListItemFactory::connect_bind`**:
   * When `GtkListView` binds an item with `list_item.position() <= 15`, the UI emits `UiCommand::LoadOlder { session }` (deduplicated in `tg-core` via `EdgeState::Loading`).
   * When in `Detached` mode and `list_item.position() >= total.saturating_sub(15)` is bound, the UI emits `UiCommand::LoadNewer { session }`.
   * **Why the viewport stays rock-solid**: while the top visible row sits at index `10..15` (`anchor_pos > 0`), `list_store.splice(0, 0, &50_older_rows)` is handled natively by `GtkListItemManager`'s red-black tree — shifting the internal anchor from `12` to `62` with zero pixel drift.
2. **Jumps and bottom pinning via `GtkListView::scroll_to`**:
   * Opening a chat at the first unread message or jumping to a reply is a single `list_view.scroll_to(target_index, gtk::ListScrollFlags::NONE, None)`.
   * `is_pinned_to_bottom` is tracked by whether the last index `n - 1` is bound combined with a small bottom-edge tolerance (`upper - page_size - value <= 24.0`), ignoring synthetic `notify::upper` recalculations from `GtkListView`.

### 3.3. Synchronous Media Box Sizing & `CellScope`

To prevent rows from jumping in height 50–200 ms after an image finishes decoding:
* TDLib metadata (`Photo`, `Video`, `Sticker`, `VideoNote`, `Document`) provides dimensions before file download begins. `tg-core` computes `PrecomputedMediaBox { width, height }` ahead of time respecting bubble constraints (e.g. `max_width = 360`, `max_height = 420`).
* In `connect_bind`, the media container **synchronously** sets `set_content_width(box.width)` / `set_content_height(box.height)` and renders a lightweight inline Blurhash/Minithumbnail. When the background worker delivers the final `gdk::MemoryTexture`, it drops into the pre-allocated box with no timeline-wide `queue_resize()`.
* Every recycled `GtkListView` / `GtkGridView` cell owns a **`CellScope`**, and the open chat view owns a **`ViewScope`**:

```rust
#[derive(Default)]
pub struct CellScope {
    aborts: Vec<futures::future::AbortHandle>,
    sources: Vec<glib::SourceId>,
    media_tokens: Vec<CancellationToken>,
    signals: Vec<(glib::Object, glib::SignalHandlerId)>,
}

impl CellScope {
    pub fn clear(&mut self) {
        for (_, sig) in self.signals.drain(..) { /* disconnect if alive */ }
        for token in self.media_tokens.drain(..) { token.cancel(); }
        for abort in self.aborts.drain(..) { abort.abort(); }
        for src in self.sources.drain(..) { src.remove(); }
    }
}

impl Drop for CellScope {
    fn drop(&mut self) { self.clear(); }
}
```

Calling `scope.clear()` as the first statement of `connect_unbind` halts sticker/custom-emoji animation ticks and cancels queued LIFO decode jobs in constant time.

---

## 4. Acceptance Criteria & Stress Tests

Every `tg-core::timeline` state transition must be backed by headless tests over `MockTransport`:
- 50 rapid chat/topic switches verifying stale `ViewportSession::epoch` updates are dropped.
- Inserting 500 messages in batches (including albums straddling page boundaries and short local-cache TDLib responses).
- Bidirectional older/newer pagination with `250–320` sliding-window trimming and `Live <-> Detached` transitions.
- Optimistic message send + `UpdateMessageSendSucceeded` preserving `EntryKey` via `ListDiffOp::Update`.
- In `GtkListView`: zero `upper`/`value` oscillations, zero `0 px` hidden rows, and zero `BorrowMutError` panics at any scroll speed.
