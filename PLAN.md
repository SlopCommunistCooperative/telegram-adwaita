# План разработки `telegram-adwaita` (Rust + GTK4 / Libadwaita)

Цель — превратить форк **Paper Plane** в быстрый, полноценный и нативный Telegram-клиент для Linux на **Rust + GTK 4 (`0.11`) / Libadwaita (`0.9`) + TDLib (`1.8.61+`, Layer 222)** с функциональным паритетом с **Telegram Desktop** (настройки, стикеры/эмодзи, боты/Mini Apps, истории, подарки, звёзды/Premium, звонки) и стабильной прокруткой **90–120 FPS**.

> **Текущий приоритет:** визуальный редизайн (macOS / floating chrome) **отложен на этап M7**. Этап стабильности и производительности **M1 завершён**, далее — **полноценный функционал Telegram Desktop (M2–M6)**.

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
| **M2** | 🔜 Далее | Привычные настройки Telegram Desktop | Многостраничный `Adw.PreferencesDialog`: Профиль, Уведомления, Приватность/2FA/Сессии, Данные/Хранилище/Автозагрузка/Прокси, Папки чатов, Внешний вид/Масштаб, Язык, Устройства |
| **M3** | 📋 План | Полноценный контент, медиа, стикеры и emoji | Видео, голосовые + видеокружки, аудиоплеер, альбомы, просмотрщик медиа, реакции, пины, форумы/топики, опросы/чек-листы, спойлеры/цитаты/код, TGS (`rlottie`/`thorvg`) + WebM стикеры, Custom Emoji в тексте/реакциях, единый Emoji/Sticker/GIF пикер |
| **M4** | 📋 План | Боты, клавиатуры и Mini Apps | Команды ботов (`/start`, меню), Inline- и Reply-клавиатуры, `@bot` inline-запросы, Deep Links (`tg://`/`t.me`), Telegram Mini Apps на **WebKitGTK 6.0 (`webkit6-rs`)**, Attach Menu Bots |
| **M5** | 📋 План | Истории, Подарки, Telegram Stars и Premium | Лента и просмотрщик Stories (+ публикация/альбомы/Live), `MessagePaidMedia` и оплата Stars, платные реакции/сообщения, баланс/транзакции Stars, Gifts & Collectible Gifts, Premium-фичи (расшифровка речи, перевод, бусты, статусы) |
| **M6** | 📋 План | Звонки и видеочаты (VoIP / WebRTC) | 1-on-1 аудио/видеозвонки и групповые видеочаты через `ntgcalls`/`tgcalls` + PipeWire + `xdg-desktop-portal` (камера/экран на Wayland) |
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

## M2 — Привычные настройки Telegram Desktop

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

## M3 — Полноценный контент сообщений, медиа, стикеры и Emoji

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

## M4 — Взаимодействие с ботами и Mini Apps

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §4](docs/TELEGRAM_DESKTOP_FEATURES.md#4-взаимодействие-с-ботами-и-mini-apps-m4).

**Задачи:**
1. **Команды ботов и `/start`:** загрузка `UserFullInfo.bot_info`, кнопка «Запустить» (`sendBotStartMessage`), меню команд (`BotCommand`) и автодополнение `/`, кликабельные `/command` в сообщениях.
2. **Inline-клавиатуры (`ReplyMarkup::InlineKeyboard`):** хранение `reply_markup` на `model::Message`, рендер сетки кнопок под пузырём, обработка всех 10 типов (`Callback` + toast/alert, `Url`, `WebApp`, `SwitchInline`, `CopyText`, `LoginUrl`, `User`, `Buy`, `CallbackWithPassword`, `CallbackGame`).
3. **Reply-клавиатуры (`ReplyMarkup::ShowKeyboard`, `RemoveKeyboard`, `ForceReply`):** сворачиваемая панель клавиатуры под полем ввода (`Text`, `RequestUsers`, `RequestChat`, `RequestPhoneNumber`, `RequestLocation`, `RequestPoll`, `WebApp`).
4. **Inline-боты (`@bot query`):** `getInlineQueryResults` с debounce, панель результатов, `sendInlineQueryResultMessage`.
5. **Telegram Mini Apps (`WebKitGTK 6.0` / `webkit6-rs`):** окно Mini App, жизненный цикл (`openWebApp` / `getMainWebApp` / `closeWebApp`), JS Bridge `TelegramWebviewProxy` (тема, кнопки, `sendWebAppData`, ссылки, инвойсы, права камеры/микрофона), Attach Menu Bots.
6. **Deep Links (`tg://` / `t.me/...`):** единый обработчик через `getInternalLinkType`.

---

## M5 — Истории, Подарки, Telegram Stars и Telegram Premium

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §5](docs/TELEGRAM_DESKTOP_FEATURES.md#5-истории-stories-подарки-gifts-stars-и-telegram-premium-m5).

**Задачи:**
1. **Истории (Stories):** сворачиваемая лента активных историй, кольца вокруг аватаров, полноэкранный просмотрщик (фото/видео/интерактивные области `StoryArea`, ответы, реакции, `openStory`/`closeStory`), карточка `MessageStory`, публикация/альбомы/Live Stories.
2. **Подарки (Gifts & Collectibles):** рендер `MessageGift` и `MessageUpgradedGift` (с фоном/моделью/номером), каталог и отправка (`getAvailableGifts`, `sendGift`), продажа за звёзды/апгрейд, вкладка подарков и коллекций в профиле.
3. **Telegram Stars (⭐):** `MessagePaidMedia` (размытое превью + разблокировка за звёзды + отправка), платные реакции (`ReactionType::Paid`), платные личные сообщения, розыгрыши (`MessageGiveaway*`), баланс и история транзакций/подписок Stars в настройках.
4. **Telegram Premium:** бейдж и `EmojiStatus`, расшифровка голосовых и видеокружков (`recognizeSpeech`), перевод сообщений и чатов (`translateMessageText`), ИИ-суммаризация (`summarizeMessage`), бусты каналов (`boostChat`).

---

## M6 — Звонки и групповые видеочаты (VoIP / WebRTC)

Подробности — в [docs/TELEGRAM_DESKTOP_FEATURES.md §6](docs/TELEGRAM_DESKTOP_FEATURES.md#6-звонки-и-групповые-видеочаты-m6).

**Задачи:**
1. Сигналинг TDLib (`Update::Call`, `createCall`, `acceptCall`, `sendCallSignalingData`, `discardCall`, `Update::GroupCall`, видеочаты).
2. Интеграция WebRTC/tgcalls медиа-движка (`ntgcalls` / `tgcalls`, за опциональной Cargo-фичей `calls`).
3. Интеграция с **PipeWire** (аудио + эхоподавление) и **`xdg-desktop-portal`** (`ashpd` для камеры и шаринга экрана на Wayland).
4. Окно звонка (эмодзи-верификация, mute, камера, экран, выбор устройств) и UI группового видеочата.

---

## M7 — Визуальный редизайн в стиле macOS Telegram + Libadwaita *(отложено)*

См. спецификацию в [docs/UX_DESIGN.md](docs/UX_DESIGN.md) и разбор референсов в [docs/MACOS_REFERENCES.md](docs/MACOS_REFERENCES.md):
1. Плавающие pill-шапка и плавающий композер (`extend-content-to-top/bottom-edge`), плавающая нижняя навигация в сайдбаре, скруглённые строки чатов.
2. Перевод оставшихся 5 XML `.ui` файлов в Blueprint (`.blp`).
3. Переход со старых `style-dark.css`/`style-hc.css` на единый `style.css` с CSS media queries (устранение предупреждений Libadwaita 1.8+).

---

## M8 — Упаковка и дистрибуция

1. Локальный инсталлятор (`install-system.sh`), `.desktop` + SVG-иконка `telegram-adwaita`.
2. RPM spec / Flatpak манифест для Fedora (с учётом опциональных фич `rlottie`, `maps`, `webapps`, `calls`).
3. Документация по сборке, обновлению и безопасному использованию собственных `api_id`/`api_hash`.
