# Архитектура `telegram-adwaita` (Rust + GTK 4 / Libadwaita + TDLib)

`telegram-adwaita` основан на кодовой базе `paper-plane` (`0.1.0-beta.5`) и сохраняет её сильную сторону — **идиоматическую GObject MVC-архитектуру** без тяжёлого промежуточного слоя и без Electron/WebView, обновлённую под современный стек **GTK 4.16+ / Libadwaita 1.8+ / TDLib 1.8.61+**.

---

## 1. Высокоуровневая схема

```
┌─────────────────────────────────────────────────────────────────────────┐
│                         GTK 4 / Libadwaita UI                           │
│  src/ui/  (Blueprint .blp + Rust GObject Composite Templates)           │
│                                                                         │
│  Window (Adw.ApplicationWindow)                                         │
│   └─ ClientManagerView                                                  │
│       └─ ClientView                                                     │
│           ├─ Login (Phone / Code / 2FA / QR / Registration)             │
│           └─ Session (Adw.NavigationSplitView)                          │
│               ├─ Sidebar (Stories, Search, Folders, ChatList)           │
│               ├─ Content (ChatHistory + ReversedListModel, ActionBar,   │
│               │           Reply/Inline Keyboards, Media/Stickers)       │
│               └─ Dialogs (PreferencesDialog, MediaViewer, StoryViewer,  │
│                           MiniApp WebView [webkit6], CallWindow)        │
└───────────────────────────────▲─────────────────────────────────────────┘
                                │ GObject Properties, Signals, gio::ListModel
┌───────────────────────────────┴─────────────────────────────────────────┐
│                Реактивная доменная модель + Сервисы                     │
│  src/model/  (GObject subclasses, без прямых виджетов)                  │
│  src/services/  (TextureCache LRU, Sticker/Media decoders, VoIP bridge) │
│                                                                         │
│  ClientManager (gio::ListModel)                                         │
│   └─ Client (id, database_info, state)                                  │
│       ├─ ClientStateAuth* (машина состояний логина)                     │
│       └─ ClientStateSession                                             │
│           ├─ ChatList / ChatFolderList / StoryList (gio::ListModel)     │
│           ├─ Chat (last_message, unread, draft, actions, reply_markup)  │
│           ├─ ChatHistoryModel + ReversedListModel (day dividers)        │
│           ├─ Message (cached markup/time, reactions, reply_markup)      │
│           ├─ User / BotInfo / BasicGroup / Supergroup (Topics) / Gifts  │
│           └─ Call / GroupCall signaling + Stars / Premium state         │
└───────────────────────────────▲─────────────────────────────────────────┘
                                │ async fn calls / Update dispatch
┌───────────────────────────────┴─────────────────────────────────────────┐
│        TDLib транспорт (tdlib-rs 1.4+) + Медиа / VoIP / WebKit          │
│  std::thread: tdlib::receive() -> async_channel (send_blocking)         │
│  Главный поток glib::MainContext: Update dispatch и модели              │
│  libtdjson.so 1.8.61 (Layer 222) | GStreamer/PipeWire | ntgcalls | WK6  │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 2. Потоковая модель и асинхронность

В отличие от многих Rust-приложений, `telegram-adwaita` **не требует `tokio`** для работы UI и TDLib:

1. **Главный поток (`glib::MainContext`):**
   * Рендеринг GTK 4, обработка событий пользователя, изменение всех `GObject`-моделей (`Chat`, `Message`, `User`, `ChatHistoryModel`).
   * Вызовы TDLib (`tdlib::functions::*`) запускаются как `async`-задачи через `glib::spawn_future_local` (обёртка `utils::spawn`).
2. **Фоновый поток приёма (`ClientManager::start_tdlib_thread`):**
   * Один выделенный `std::thread` крутит блокирующий `tdlib::receive()` и перекладывает входящие `(tdlib::enums::Update, ClientId)` в `async_channel::Sender`.
   * Приёмник на стороне `glib::MainContext` просыпается без polling, находит нужный `model::Client` по `ClientId` и маршрутизирует `Update` в активное состояние (`ClientStateAuth` или `ClientStateSession`).
3. **Тяжёлые фоновые операции (декодирование изображений, `rlottie`):**
   * Выполняются в пуле потоков (`gio::spawn_blocking` / отдельный поток декодера), отдавая в UI уже готовые `gdk::Texture` / кадры.

Преимущество такой схемы: **ноль `Arc<Mutex<...>>` в UI-слое**, детерминированное обновление `gio::ListModel` в главном потоке без гонок данных и минимальный расход памяти.

---

## 3. Ответственность слоёв и модулей

### 3.1. `src/model/` — GObject-модели данных
* `client_manager.rs` / `client.rs` — жизненный цикл нескольких аккаунтов, хранение баз данных TDLib в `~/.local/share/telegram-adwaita/db*`, передача `api_id`/`api_hash` (в том числе runtime через переменные окружения / настройки).
* `client_state_session.rs` — центральный кэш объектов сессии (`users`, `basic_groups`, `supergroups`, `secret_chats`, `chats`), маршрутизация всех `Update*` от TDLib.
* `chat_list.rs` / `chat_folder_list.rs` — реактивные `gio::ListModel` со списком чатов, сортировкой по `order` и фильтрацией по папкам/архиву.
* `chat_history_model.rs` — `gio::ListModel` истории одного чата: хранит `VecDeque<ChatHistoryItem>`, вставляет разделители дней (`DayDivider`), подгружает старые сообщения порциями по мере скролла вверх.
* `message.rs` — модель сообщения: контент, автор, статус отправки, пересылка, реакции (`MessageInteractionInfo`).

### 3.2. `src/ui/` — GTK 4 / Libadwaita представления
* Все крупные экраны и строки сообщений — это `gtk::CompositeTemplate` с описанием в **Blueprint (`.blp`)**.
* Свойства моделей напрямую привязаны к виджетам через GObject expressions (`bind template.chat.title`), что уменьшает ручной клей-код в Rust.
* `session/content/message_row/` — модульная фабрика рендеринга разных типов сообщений (`text`, `photo`, `video`, `document`, `sticker`, `location`, `venue`, `reply`, `bubble`).
* `components/` — переиспользуемые виджеты (`Avatar`, `MessageEntry`, `CircularProgressBar`, `Sticker`, `Map` и др.).

### 3.3. Ключевые архитектурные улучшения (M1–M6)
1. **Производительность главного потока (M1, см. [PERFORMANCE_OPTIMIZATION.md](PERFORMANCE_OPTIMIZATION.md)):**
   * Единый **LRU `TextureCache`** для аватаров, превью фото, миниатюр и кадров стикеров — полный отказ от синхронного `gdk::Texture::from_filename` на главном потоке.
   * Переход `ChatHistory` на `ReversedListModel` + `gtk::SignalListItemFactory` (`setup`/`bind`/`unbind`) с переиспользованием подвиджетов и паузой медиа вне экрана.
   * Удаление устаревшего `gsk::GLShader` (несовместимого с Vulkan-рендерером GTK 4.16+) и мутаций Pango внутри `measure()`.
   * Debounce `view_messages`, ленивый `get_message_properties` (по ПКМ), кэширование Pango markup/времени в `model::Message`, `send_blocking` в потоке TDLib.
2. **Устойчивая работа с TDLib-схемой (M1):**
   * Патч/обёртка `tdlib-rs` против паник на новых/nullable полях (`Gift.background` и др.) — вместо `.unwrap()` при десериализации возвращать безопасные ошибки и дефолты.
3. **Модульные опциональные подсистемы за Cargo features (M3–M6):**
   * `rlottie` / `thorvg` + GStreamer — декодирование TGS/WebM стикеров, голосовых (Opus), видеокружков и видео.
   * `webapps` (`webkit6` / WebKitGTK 6.0) — изолированный хост Telegram Mini Apps с JS Bridge `TelegramWebviewProxy`.
   * `calls` (`ntgcalls` / `tgcalls` + PipeWire + `ashpd` portals) — 1-on-1 VoIP и групповые видеочаты на Wayland.
4. **Безопасная работа с API-ключами:** загрузка `TELEGRAM_API_ID` / `TELEGRAM_API_HASH` из env / CLI (реализовано в M0; ключи не коммитятся в репозиторий).
5. **Унификация UI-шаблонов (M7):** перевод оставшихся 5 `.ui` XML-файлов на `.blp` и миграция `style-dark.css`/`style-hc.css` на CSS media queries.

---

## 4. Сборка и ресурсы

* **Meson** компилирует `.blp` → `.ui` (через `blueprint-compiler`), собирает `.gresource` бандл, компилирует GSettings-схему и переводы `gettext`, генерирует `src/config.rs`, а затем вызывает **Cargo** для сборки Rust-бинарника.
* На этапе быстрой разработки UI предусмотрена настройка удобного dev-скрипта (`meson compile -C _build`), чтобы цикл «правка `.blp`/`.rs` → перезапуск» занимал секунды.
