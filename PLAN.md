# План разработки `telegram-adwaita` (Rust + GTK4 / Libadwaita)

Цель — превратить форк **Paper Plane** в быстрый, полноценный и нативный Telegram-клиент для Linux на **Rust + GTK 4 (`0.11`) / Libadwaita (`0.9`) + TDLib (`1.8.61+`, Layer 222)** с функциональным паритетом с **Telegram Desktop** (настройки, стикеры/эмодзи, боты/Mini Apps, истории, подарки, звёзды/Premium, звонки) и стабильной прокруткой **90–120 FPS**.

> **Текущий приоритет:** визуальный редизайн (macOS / floating chrome) **отложен на этап M7**. Этапы **M0–M4 завершены** (с опорой на референс **Unigram `v13.4.1`** в `../_tg-refs/Unigram`), далее — **M5 (Stars, Premium, Подарки, Истории) → M6 (Звонки)**.

Референсная кодовая база:
- `../_tg-refs/Unigram` (`v13.4.1`, прямой TDLib-клиент Layer 222+) — эталон TDLib-интеграции, сервисов (`ClientService.*`, `StoryService`, `TranslateService`, `Services/Calls/*`), `DialogViewModel.*`, `WebAppWindow` (~40 событий JS Bridge), `GiftHelper` и `Telegram.Rust` (`tlottie`, `libprisma`).

Документация проекта:
- [docs/MIGRATION_PLAN.md](docs/MIGRATION_PLAN.md) — отчёт по завершённой миграции форка M0 на Fedora 45
- [docs/PERFORMANCE_OPTIMIZATION.md](docs/PERFORMANCE_OPTIMIZATION.md) — аудит падений и просадки FPS (~40 → 90–120 FPS) и отчёт/план оптимизации каркаса (**M1 — выполнено**)
- [docs/TELEGRAM_DESKTOP_FEATURES.md](docs/TELEGRAM_DESKTOP_FEATURES.md) — полная спецификация фич Telegram Desktop и маппинг на TDLib 1.8.61 / Linux-стек
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — архитектура слоёв, потоков, кэшей, GObject-моделей и сервисов
- [docs/UX_DESIGN.md](docs/UX_DESIGN.md) — UX/UI-спецификация редизайна *(отложено до M7)*
- [docs/MACOS_REFERENCES.md](docs/MACOS_REFERENCES.md) — разбор визуальных референсов *(отложено до M7)*

---

## Обзор вех (Milestones)

| Веха | Статус | Фокус | Результат |
|---|---|---|---|
| **M0** | ✅ Готово | Оживление форка и миграция стека | Ребрендинг в `telegram-adwaita`, переезд на `tdlib-rs 1.4` (`TDLib 1.8.61`), `gtk4 0.11`, `libadwaita 0.9`, замена `GtkListView.reversed` на `ReversedListModel`; проект собирается и авторизуется в живом аккаунте на Fedora 45 |
| **M1** | ✅ Готово | Стабильность и оптимизация каркаса | Фикс крашей (`selection.rs`, `tdlib-rs` `missing field background`), `TextureCache` + асинхронные аватары/фото, удаление `GLShader`, `SignalListItemFactory` + пулинг виджетов, debounce `view_messages`, ленивый `get_message_properties`; плавные **90–120 FPS** |
| **M2** | ✅ Готово | Привычные настройки Telegram Desktop | Многостраничный `Adw.PreferencesDialog` (`Ctrl+,`, поиск): Профиль, Уведомления, Приватность/2FA/Сессии, Данные/Хранилище/Автозагрузка/Прокси, Папки чатов, Внешний вид/Масштаб/24ч/Анимации/Enter-Ctrl+Enter/Язык |
| **M3** | ✅ Готово | Полноценный контент, медиа, стикеры и emoji | Видео, голосовые + видеокружки, аудиокарточки, полноэкранный просмотрщик медиа, реакции + пикер, пины, поиск (`Ctrl+F`), пересылка/ссылки, форумы/топики, опросы/чек-листы/контакты/кости, спойлеры/цитаты/код, WebP/WebM стикеры, кэш Custom Emoji, единый Emoji/Sticker/GIF пикер, отправка любых файлов |
| **M3.5** | ✅ Готово | Доводка M3 и ядро TDLib (по Unigram) | `openChat`/`closeChat` + фоновая батч-верификация файлов (`file_verifier`), медиа-альбомы (`media_album_id` + `MessageAlbum`), анимированные TGS-стикеры и Custom Emoji (`tlottie` + `flate2`), глобальный `MediaPlaybackService` + `MediaPlayerBar` + запись голосовых (`gst-launch-1.0`/PipeWire), мультивыбор сообщений + массовая пересылка/удаление, полный `ChatInfoWindow` с ленивыми вкладками (59/59 unit-тестов) |
| **M4** | ✅ Готово | Боты, Deep Links, клавиатуры и Mini Apps | **M4.1** Единый `LinkHandler` (`getInternalLinkType` + `MessageLabel`), **M4.2** Команды `/start`, Inline- и Reply-клавиатуры + `ChooseChatsDialog`, **M4.3** `@bot` inline-запросы (`InlineResultsBar`), **M4.4** Telegram Mini Apps на **WebKitGTK 6.0 (`webkit6`)** с `WebAppWindow` + JS Bridge + `WebAppStorage` (149/149 unit-тестов) |
| **M4.5** | ✅ Готово | Оптимизация рантайма, гигиена сборки и мини-рефакторинг | Убраны хвосты PaperPlane и `PaplSnow`, dev-бинарник сжат с 495 МБ до ~97 МБ (`showcase` под feature-флагом), GResource → `/io/github/mrcook1e/TelegramAdwaita/`, 5 последних `.ui` → `.blp`, `SignalListItemFactory` + `unbind()` в сайдбаре/поиске/контактах, кэш разметки/дат и пулы `MessageRow`/`PlayerStream`, распил монолитов и выделение `src/services/` (174/174 unit-тестов) |
| **M5** | 🔜 Далее | Stars, Premium, Подарки и Истории | **M5.1** Общий `PaymentFormDialog`, Stars, `MessagePaidMedia`, платные реакции/ЛС, розыгрыши → **M5.2** Premium (перевод, `recognizeSpeech`, `EmojiStatus`, бусты, суммаризация) → **M5.3** Gifts & Collectibles → **M5.4** Stories (лента, `StoryViewer` + `StoryArea`, публикация/альбомы/Live) |
| **M6** | 📋 План | Звонки и видеочаты (VoIP / WebRTC) | Чёткое разделение как в Unigram (`Services/Calls/*`): Rust TDLib-сигналинг (`Call` / `GroupCall`) + медиа-движок `ntgcalls`/`tgcalls` (Cargo feature `calls`) + PipeWire + `xdg-desktop-portal` (`ashpd`) |
| **M7** | 🧊 Отложено | Визуальный редизайн (macOS / Adwaita) | Плавающие pill-шапка и композер (`extend-content-to-top/bottom-edge`), скруглённые строки, перевод оставшихся `.ui` в `.blp`, полировка тем |
| **M8** | 📋 План | Упаковка и дистрибуция | `install-system.sh`, `.desktop` + иконка, RPM / Flatpak манифест, инструкция по `api_id`/`api_hash` |

---

## M0 — Оживление форка и миграция стека (✅ Завершено)

**Что сделано:**
1. Ребрендинг в `telegram-adwaita` (`io.github.mrcook1e.TelegramAdwaita`), переименованы `.desktop`, `.gschema.xml`, `.metainfo.xml`, SVG-иконки, [po/POTFILES.in](po/POTFILES.in).
2. Обновлён стек в [Cargo.toml](Cargo.toml): `tdlib-rs 1.4.0` (`TDLib 1.8.61`, `download-tdlib`), `gtk4 0.11` (`gnome_47`, `blueprint`), `libadwaita 0.9` (`v1_8`); удалены `origami` (заменён на `Adw.Spinner`), `gtk-rlottie` и `libshumate` (временные безопасные заглушки).
3. Обновлён `blueprint-compiler` до `v0.18.0`, настроена автокомпиляция `gschemas.compiled` и `$ORIGIN` RUNPATH для `libtdjson.so.1.8.61`.
4. Убрано нестандартное свойство `GtkListView.reversed` (из старого патча GTK в Paper Plane), добавлен адаптер `ReversedListModel` в [chat_history.rs](src/ui/session/content/chat_history.rs).
5. Проведён живой запуск на Fedora 45 (Wayland): авторизация пройдена, список чатов и переписка открываются.

---

## M1 — Стабильность и оптимизация каркаса (90–120 FPS) (✅ Завершено)

Подробный построчный разбор — в [docs/PERFORMANCE_OPTIMIZATION.md](docs/PERFORMANCE_OPTIMIZATION.md).

**Задачи:**
1. **Фикс найденных рантайм-крашей:**
   - исправить `attempt to subtract with overflow` при переключении на пустую папку в [selection.rs](src/ui/session/sidebar/selection.rs#L234);
   - пропатчить `tdlib-rs` (`Gift.background` / `#[serde(default)]` и безопасная обработка ошибок десериализации вместо `.unwrap()`) — устраняет панику `missing field 'background'` в `get_message` / `get_chat_history`;
   - убрать `unimplemented!()` для `MessageReplyTo::Story` в [reply.rs](src/ui/session/content/message_row/reply.rs#L118), убрать `utils::block_on` и лишний `save_message_as_draft` в read-only каналах в [chat_action_bar.rs](src/ui/session/content/chat_action_bar.rs);
   - убрать небезопасные `.unwrap()` при чтении файлов аватаров.
2. **Оптимизация профиля сборки:** включить `opt-level = 1` для dev и `opt-level = 3` для зависимостей в [Cargo.toml](Cargo.toml).
3. **Глобальный `TextureCache` и 100% асинхронная работа с графикой:**
   - убрать синхронный `gdk::Texture::from_filename` с главного потока в [avatar.rs](src/ui/components/avatar.rs);
   - кэшировать текстуры аватаров, миниатюр и отмасштабированных превью фото (`LRU` по памяти).
4. **Оптимизация рендера (Vulkan/NGL):**
   - удалить устаревший `gsk::GLShader` из [background.rs](src/ui/session/content/background.rs) и [snow.rs](src/ui/components/snow.rs); запекать фон в одну кэшированную текстуру (или чистый фон);
   - облегчить CSS-тени пузырей, сравнить `vulkan` vs `ngl` на предмет `VK_SUBOPTIMAL_KHR`.
5. **Оптимизация `GtkListView` и ресайклинга строк:**
   - перевести `ChatHistory` на `gtk::SignalListItemFactory` (`setup`/`bind`/`unbind`) с паузой GIF/видео при `unbind`;
   - не пересоздавать `Avatar`, `MessageReply` и типовые подвиджеты внутри [message_row/mod.rs](src/ui/session/content/message_row/mod.rs) и [bubble.rs](src/ui/session/content/message_row/bubble.rs);
   - убрать `pango::find_base_dir` и мутацию `AttrList` из `MessageLabel::measure()` в [label.rs](src/ui/session/content/message_row/label.rs);
   - кэшировать Pango markup и форматированное время в `model::Message`.
6. **Снятие IPC-шторма при скролле:**
   - debounce для `view_messages` (350–500 мс вместо вызова на каждый пиксель скролла);
   - ленивый `get_message_properties` (только при открытии контекстного меню, а не на каждый видимый элемент);
   - заменить `glib::spawn_future` в потоке `tdlib::receive()` на `sender.send_blocking(...)`.

**Критерий готовности (DoD):**
- 0 паник на живом аккаунте (папки, каналы, подарки, истории, реплаи);
- плавный скролл чата и сайдбара **85–90 FPS** (на 90 Гц) / **115–120 FPS** (на 120 Гц) по GTK Inspector / Sysprof.

---

## M2 — Привычные настройки Telegram Desktop (✅ Завершено)

Подробный список разделов и TDLib API — в [docs/TELEGRAM_DESKTOP_FEATURES.md §2](docs/TELEGRAM_DESKTOP_FEATURES.md#2-привычные-настройки-telegram-desktop-m2).

**Задачи:**
1. Перевести настройки с устаревшего `Adw.PreferencesWindow` на многостраничный `Adw.PreferencesDialog` (с навигацией по разделам).
2. **Профиль:** редактирование имени, bio, username, даты рождения, фото профиля, личного канала.
3. **Уведомления и звуки:** настройки по скоупам (личные/группы/каналы), исключения, превью, системные уведомления.
4. **Конфиденциальность и безопасность:** правила приватности (`UserPrivacySetting`), 2FA-пароль, чёрный список, **Активные сессии/устройства** (просмотр и завершение), TTL аккаунта и автоудаление сообщений.
5. **Данные и хранилище:** статистика кэша по категориям, автозагрузка медиа, лимит кэша, **Прокси** (SOCKS5 / HTTP / MTProto + пинг), архивация новых чатов.
6. **Папки чатов:** создание, редактирование, порядок, шаринг по ссылкам.
7. **Внешний вид и поведение:** тема, масштаб/размер шрифта, фон чата, 24h формат, отключение автоанимаций, отправка `Enter`/`Ctrl+Enter`, язык.

---

## M3 — Полноценный контент сообщений, медиа, стикеры и Emoji (✅ Завершено)

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §3, §7](docs/TELEGRAM_DESKTOP_FEATURES.md#3-стикеры-gif-и-emoji-m3).

**Задачи:**
1. **Медиа и базовые сообщения:**
   - включить `MessageVideo` (превью + плеер без автозапуска всех видео в ленте), добавить полноэкранный медиа-просмотрщик (фото/видео, зум, листание, сохранение);
   - реализовать `MessageVoiceNote` (waveform + воспроизведение/запись через GStreamer/PipeWire), `MessageVideoNote` (видеокружки) и `MessageAudio` (верхний мини-плеер);
   - группировка медиа-альбомов (`media_album_id`);
   - отправка любых файлов (убрать ограничение `PHOTO_MIME_TYPES` в `select_file`), видео, голосовых и пересылка/мультивыбор.
2. **Реакции, пины, форумы, интерактивы, текст:**
   - реакции под пузырями + поповер выбора реакций;
   - плашка закреплённого сообщения + переход;
   - форумы и топики супергрупп (`getForumTopics`, `getForumTopicHistory`);
   - `MessagePoll`, `MessageChecklist`, `MessageContact`, `MessageDice`;
   - расширенное форматирование: спойлеры, цитаты (`BlockQuote`/`ExpandableBlockQuote`), блоки кода с копированием, поиск внутри чата (`Ctrl+F`).
3. **Стикеры и Emoji:**
   - вернуть полноценный рендер `TGS` (обновлённый локальный `gtk-rlottie` или `thorvg`) и добавить `WebM` видеостикеры (GStreamer VP9+alpha) с автопаузой вне экрана;
   - **Custom Emoji** (`TextEntityType::CustomEmoji`, `getCustomEmojiStickers`, рендер через `pango::AttrShape` + `snapshot()` в `MessageLabel`, `EmojiStatus`);
   - единый **пикер Emoji / Custom Emoji / Стикеров / GIF** + предпросмотр и добавление стикерпаков.

---

## M3.5 — Стабилизация M2/M3 и закрытие базового долга (✅ Завершено)

Аудит после M3 и сверка с **Unigram (`v13.4.1`)** выявили 6 ключевых пробелов, которые нужно закрыть до старта ботов и Stories:

1. **TDLib lifecycle чатов и батч-верификация файлов** *(референс: `Unigram/Telegram/Services/ClientService.Files.cs`)*:
   - Вызывать `tdlib::functions::open_chat` / `close_chat` при открытии/смене/закрытии чата (убрать `FIXME` в [src/model/chat.rs](src/model/chat.rs#L241)).
   - Фоновая батч-проверка существования локальных файлов кэша TDLib с вызовом `deleteFile`, если файл удалён с диска.
2. **Медиа-альбомы (`media_album_id`)** *(референс: `Unigram/Telegram/ViewModels/DialogViewModel.Messages.cs`)*:
   - Группировка подряд идущих сообщений с одинаковым `media_album_id != 0` в единый элемент `ChatHistoryItem::Album` в `ChatHistoryModel`.
   - Коллажная раскладка 2–10 медиа (фото/видео) с корректным открытием конкретного элемента в `MediaViewer` и общей подписью/индикаторами.
3. **Анимированные TGS-стикеры и Custom Emoji** *(референс: `Unigram/Telegram.Rust` → `tlottie`)*:
   - Убрать статический fallback-превью для TGS в [src/ui/components/sticker.rs](src/ui/components/sticker.rs#L487): подключить нативный Rust-декодер Lottie/TGS (gzip + JSON/Lottie рендер кадров в `gdk::MemoryTexture` на фоновом потоке с LRU-кэшем и автопаузой при `unmap`).
4. **Единый `MediaPlaybackService` + верхний мини-плеер + запись голосовых** *(референс: `Unigram/Telegram/Services/PlaybackService.cs`)*:
   - Синглтон-менеджер воспроизведения аудио/голосовых/кружков: при запуске нового ставится на паузу предыдущее, поддерживаются скорость `1× / 1.5× / 2×`, автопереход к следующему голосовому/треку и закреплённая верхняя полоса мини-плеера в шапке сессии/чата.
   - Кнопка записи голосового сообщения в `ChatActionBar` (захват через PipeWire / `gst-launch-1.0` → Opus/OGG, таймер, отмена, waveform, отправка `InputMessageVoiceNote`).
5. **Мультивыбор сообщений в чате:**
   - Режим выделения нескольких сообщений (через контекстное меню «Выбрать» / чекбоксы), нижняя панель действий: массовая пересылка (`ForwardDialog`), массовое удаление (`deleteMessages`) и отмена.
6. **Полноценный профиль чата / пользователя (`ChatInfoWindow`):**
   - Расширить [src/ui/session/content/chat_info_window.rs](src/ui/session/content/chat_info_window.rs): био/username/телефон/описание/уведомления/кнопки действий + вкладки Shared Media (`searchChatMessages`: Фото/Видео, Файлы, Ссылки, Аудио, Голосовые) и список участников для групп/супергрупп.

---

## M4 — Взаимодействие с ботами, Deep Links и Mini Apps (✅ Завершено)

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §4](docs/TELEGRAM_DESKTOP_FEATURES.md#4-взаимодействие-с-ботами-и-mini-apps-m4). Порядок скорректирован по зависимостям Unigram:

1. **M4.1 — Единый роутер Deep Links (`tg://` / `t.me/...`)** *(референс: `MessageHelper.cs`, `TLNavigationService.cs`)*: единый `LinkHandler` через `getInternalLinkType` (без самописных регулярок) — фундамент для кнопок ботов, Mini Apps, стикерпаков, прокси, инвойсов и историй.
2. **M4.2 — Команды ботов, `/start`, Inline- и Reply-клавиатуры** *(референс: `ChatStartButton.cs`, `ReplyMarkupInlinePanel.cs`, `ReplyMarkupPanel.cs`, `DialogViewModel.Messages.cs`)*:
   - Загрузка `UserFullInfo.bot_info`, кнопка «Запустить» (`sendBotStartMessage`), меню команд (`BotCommand`) и автодополнение `/`, кликабельные `/command`.
   - Хранение `reply_markup` на `model::Message` и `Update::ChatReplyMarkup` на `model::Chat`; сетка Inline-кнопок под пузырём (спиннер при `getCallbackQueryAnswer`, `CallbackWithPassword` с 2FA, `Url`, `WebApp`, `SwitchInline`, `CopyText`, `LoginUrl`, `User`, `Buy`, `CallbackGame`).
   - Панель Reply-клавиатуры (`ShowKeyboard`, `RemoveKeyboard`, `ForceReply`) + переиспользуемый `ChooseChatsDialog` для `RequestUsers`/`RequestChat`.
3. **M4.3 — Inline-боты (`@bot query`)** *(референс: `DialogViewModel.Inline.cs`, `InlineBotResultsView.xaml.cs`)*: `getInlineQueryResults` с debounce и пагинацией, панель результатов (список + медиа-сетка), `sendInlineQueryResultMessage`.
4. **M4.4 — Telegram Mini Apps (`webkit6` / WebKitGTK 6.0, feature `webapps`)** *(референс: `WebAppWindow.xaml.cs`, `WebViewer.cs`, `WebAppStorage.cs`)*: окно Mini App, `openWebApp`/`getMainWebApp`/`closeWebApp`, JS Bridge `window.TelegramWebviewProxy.postEvent` (~40 событий: тема, viewport/safe_area, Main/Secondary/Back/Settings кнопки, closing behavior, `data_send`, `invoke_custom_method`, `open_link`/`open_tg_link`/`open_popup`, `device_storage`/`secure_storage`, Attach Menu Bots + корректные десктоп-фолбеки для биометрии/сенсоров).

---

## M4.5 — Оптимизация и мини-рефакторинг перед M5 (✅ Завершено)

**Что сделано:**
1. **Сборка и гигиена репозитория:** сжата dev-отладочная информация в [Cargo.toml](Cargo.toml) (`debug = "line-tables-only"`, `debug = 0` для зависимостей; бинарник `_build/src/telegram-adwaita` уменьшен с 495 МБ до ~97 МБ), `showcase` вынесен под Cargo feature `showcase`, починен `RPATH` в [build.rs](build.rs), унифицирован `--target-dir` для `clippy` в [src/meson.build](src/meson.build). Удалены устаревшие файлы Paper Plane (`PaperPlane.doap`, `gtk-reversed-list.patch`, `paper-plane.pot`, неиспользуемый `chat_info_window.blp`, заглушка `PaplSnow`), обновлён [po/POTFILES.in](po/POTFILES.in), префикс GResource переведён на `/io/github/mrcook1e/TelegramAdwaita/`.
2. **Рантайм и рендеринг (GTK4 / GSK / Медиа):**
   - В [data/resources/style.css](data/resources/style.css) убраны лишние `transition` со строк истории и `filter`/`box-shadow` в high-contrast, исправлен селектор `chatlist row .unread-count-muted`.
   - Иконки уведомлений в [src/ui/window.rs](src/ui/window.rs) переведены на асинхронный `texture_cache`; в [background.rs](src/ui/session/content/background.rs) запекание фона при ресайзе вынесено на debounce-таймер.
   - `ContactsWindow`, `SidebarChatList`, `SidebarSearch` переведены с `GtkBuilderListItemFactory` на `SignalListItemFactory` с `unbind()`; починен ресайклинг `ChatFolderBar`, утечка дочернего виджета в `SearchRow`, добавлены debounce + generation-guard в поиск, заменён `ObjectExpression` в `PaplSidebarAvatar` на `SignalGroup`, оптимизирован `SidebarRow`.
   - В ленте чата: кэширование разметки (`VoiceNote`, `Poll`, `Checklist`) и `DayDivider`, fast-path для `inline_keyboard::populate`, `unbind()` для пула `MessageRow`, бинарный поиск по ID в `ChatHistoryModel`, точечное обновление выделения строки в `ChatHistory`.
   - В медиа: увеличен HiDPI-порог кэша кадров в [tgs_renderer.rs](src/services/tgs_renderer.rs) (`2 MiB`) и убраны лишние попиксельные аллокации; переиспользуется один `PlayerStream` в `MediaViewer` и `MessageVideo`; улучшена остановка воркера в `WebmAnimation`.
3. **Архитектура и Blueprint:** все 5 оставшихся `.ui` переведены в `.blp`, распилены монолиты (`chat_action_bar/`, `chat_info/`, `web_app_window/`, `web_app_bridge/`, `link_handler/`), корневые сервисы выделены в [src/services/](src/services/mod.rs).

---

## M5 — Stars, Telegram Premium, Подарки и Истории

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §5](docs/TELEGRAM_DESKTOP_FEATURES.md#5-истории-stories-подарки-gifts-stars-и-telegram-premium-m5). Порядок скорректирован по зависимостям (общие платежи Stars нужны раньше подарков и `web_app_open_invoice`):

1. **M5.1 — Инвойсы, Telegram Stars (⭐) и платный контент** *(референс: `StarsPage.xaml.cs`, `PaidMessageHelper.cs`, `ChatStarsPage.xaml.cs`)*: общий `PaymentFormDialog` (`getPaymentForm`/`sendPaymentForm`), `MessagePaidMedia` (блюр + разблокировка + отправка), платные реакции (`addPendingPaidMessageReaction` + 5-сек отмена + `commitPendingPaidMessageReactions`), платные ЛС, розыгрыши (`MessageGiveaway*`), баланс/транзакции/подписки Stars в настройках.
2. **M5.2 — Telegram Premium** *(референс: `TranslateService.cs`, `DialogViewModel.Translate.cs`)*: бейдж и `EmojiStatus`, расшифровка голосовых и кружков (`recognizeSpeech`), перевод сообщений и чатов (`translateMessageText`), ИИ-суммаризация (`summarizeMessage`), бусты каналов (`boostChat`, `MessageChatBoost`).
3. **M5.3 — Подарки и коллекции (Gifts & Collectibles)** *(референс: `GiftHelper.cs`, `GiftMarketPage.xaml.cs`, `ProfileGiftsTabPage.xaml.cs`)*: рендер `MessageGift` и `MessageUpgradedGift` (фон/модель/номер + TGS-анимация), каталог и отправка (`getAvailableGifts`, `sendGift`), продажа/апгрейд/передача, вкладка подарков и коллекций в профиле.
4. **M5.4 — Истории (Stories)** *(референс: `StoryService.cs`, `ClientService.StoryList.cs`, `Views/Stories/*`)*: сворачиваемая лента активных историй, кольца вокруг аватаров, полноэкранный просмотрщик на `GtkOverlay` (фото/видео/Live, кликабельные `StoryArea`, ответы, реакции, `openStory`/`closeStory`), карточка `MessageStory`, публикация/альбомы/архив.

---

## M6 — Звонки и групповые видеочаты (VoIP / WebRTC)

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §6](docs/TELEGRAM_DESKTOP_FEATURES.md#6-звонки-и-групповые-видеочаты-m6). Референс: `Unigram/Telegram/Services/Calls/` (`VoipCall.cs`, `VoipGroupCall.cs`, `VoipGroupCallParticipants.cs`) и `Telegram.Native.Calls`.

**Задачи:**
1. **Сигналинг TDLib (чистый Rust, без привязки к движку):** `src/model/call.rs` и `src/model/group_call.rs` (`Update::Call`, `createCall`, `acceptCall`, `sendCallSignalingData`, `discardCall`, `Update::GroupCall`, видеочаты, поднятие руки, участники).
2. **Медиа-движок (Cargo feature `calls`):** интеграция `ntgcalls` / C++-прослойки `TelegramMessenger/tgcalls`.
3. **Ввод-вывод на Wayland:** **PipeWire** (аудио + AEC) и **`xdg-desktop-portal`** (`ashpd` для камеры и шаринга экрана).
4. **UI звонков:** `CallWindow` (4 эмодзи верификации, mute, камера, экран, выбор устройств), `GroupCallWindow` (сетка участников), верхняя плашка активного звонка (`CallTitleBarIndicator`).

---

## M7 — Визуальный редизайн в стиле macOS Telegram + Libadwaita *(отложено)*

См. спецификацию в [docs/UX_DESIGN.md](docs/UX_DESIGN.md) и разбор референсов в [docs/MACOS_REFERENCES.md](docs/MACOS_REFERENCES.md):
1. Плавающие pill-шапка и плавающий композер (`extend-content-to-top/bottom-edge`), плавающая нижняя навигация в сайдбаре, скруглённые строки чатов.
2. ~~Перевод оставшихся 5 XML `.ui` файлов в Blueprint (`.blp`).~~ *(Выполнено в M4.5)*
3. ~~Переход со старых `style-dark.css`/`style-hc.css` на единый `style.css` с CSS media queries.~~ *(Выполнено в M4.5)*

---

## M8 — Упаковка и дистрибуция

1. Локальный инсталлятор (`install-system.sh`), `.desktop` + SVG-иконка `telegram-adwaita`.
2. RPM spec / Flatpak манифест для Fedora (с учётом опциональных фич `rlottie`, `maps`, `webapps`, `calls`).
3. Документация по сборке, обновлению и безопасному использованию собственных `api_id`/`api_hash`.
