# Аудит стабильности и производительности каркаса (`telegram-adwaita` → 90–120 FPS)

Документ фиксирует результаты живого тестирования сборки после M0 на Fedora 45 (GTK `4.24.2`, Libadwaita `1.10.0`, Wayland + Vulkan, экран 90 Гц, бюджет кадра **11.1 мс**) и построчного аудита кода `telegram-adwaita`.

> **Цель этапа M1:** устранить все найденные краши рантайма и убрать узкие места в главном потоке и рендеринге GTK 4, чтобы прокрутка длинных чатов и списка чатов стабильно держала **90–120 FPS** (без рывков, подвисаний и просадок до ~40 FPS) до начала наращивания нового функционала.

---

## 1. Критические рантайм-ошибки (зафиксированы в логах первого запуска)

Перед оптимизацией FPS необходимо закрыть 4 конкретных дефекта, зафиксированных в реальном прогоне:

### 1.1. Краш при переключении на пустую папку чатов (`selection.rs:234`)
- **Лог:** `thread 'main' panicked at src/ui/session/sidebar/selection.rs:234:57: attempt to subtract with overflow`
- **Причина:** в [src/ui/session/sidebar/selection.rs](../src/ui/session/sidebar/selection.rs#L233-L234) при `position == gtk::INVALID_LIST_POSITION` и пустой модели (`self.n_items() == 0`) вычисляется `self.n_items() - 1` (`0u32 - 1` → паника).
- **Решение:** проверять `let n = self.n_items(); if n > 0 { self.selection_changed(old_position.min(n - 1), 1); }` (и аналогично защитить `self.n_items().saturating_sub(position)` на строке 238).

### 1.2. Паника десериализации в `tdlib-rs 1.4.0`: `missing field 'background'`
- **Лог:**
  - `panicked at .../tdlib-rs-.../out/generated.rs:24435` (`get_message`)
  - `panicked at .../tdlib-rs-.../out/generated.rs:25459` (`get_chat_history`)
  - `Error("missing field \`background\`", line: 0, column: 0)`
- **Причина:** в `tdlib-rs 1.4.0` генератор определяет nullable-поля по фразе `"may be null"` в комментариях `tl/api.tl`. В TDLib 1.8.61 у структуры `Gift` (`tl/api.tl:1392`: `//@background Background of the gift`) комментарий не содержит `"may be null"`, поэтому `tdlib-rs` сгенерировал `pub background: crate::types::GiftBackground` вместо `Option<GiftBackground>`. При получении обычного подарка (без кастомного фона) TDLib опускает поле `background` в JSON, и `serde_json::from_value(response).unwrap()` паникует в главном потоке при открытии любого чата с подарком (аналогичный риск есть у `MessageChatSetBackground` / новых полей других сущностей).
- **Решение:**
  1. Подключить локальный патч `tdlib-rs` через `[patch.crates-io]` (или обновить версию `tdlib-rs`, если баг исправлен выше `1.4.0`): сделать `Gift.background` (`Option<GiftBackground>` или `#[serde(default)]` на `GiftBackground`), а также заменить жёсткий `.unwrap()` при десериализации ответов/апдейтов на возврат `Err` / логирование, чтобы единичное новое поле TDLib никогда не роняло весь клиент.
  2. Проверить остальные `unimplemented!()` в рендере сообщений (например, `MessageReplyTo::Story` в [src/ui/session/content/message_row/reply.rs](../src/ui/session/content/message_row/reply.rs#L118) — заменить на аккуратное отображение «Ответ на историю»).

### 1.3. Спам `set_chat_draft_message` в каналах без прав администратора
- **Лог:** `WARN chat_action_bar > Error setting a draft message: Error { code: 400, message: "Need administrator rights in the channel chat" }`
- **Причина:** в [src/ui/session/content/chat_action_bar.rs](../src/ui/session/content/chat_action_bar.rs#L734-L736) `set_chat()` безусловно вызывает `save_message_as_draft()` при переключении с любого чата (даже если это read-only канал и поле ввода пустое/скрыто). Кроме того, на строке 346 и 429 используется `utils::block_on(...)`, рекурсивно блокирующий главный цикл GTK.
- **Решение:** сохранять черновик только если у пользователя есть право писать в чат и текст/режим ответа действительно менялся; убрать все вызовы `utils::block_on` в пользу `utils::spawn`.

### 1.4. Небезопасные `.unwrap()` при загрузке аватаров и изображений
- В [src/ui/components/avatar.rs](../src/ui/components/avatar.rs#L189) и [src/ui/window.rs](../src/ui/window.rs#L199) вызов `gdk::Texture::from_filename(...).unwrap()` уронит приложение при повреждённом/удалённом файле кэша. Заменить на `if let Ok(texture) = ...` с логированием.

---

## 2. Почему сейчас ~40 FPS вместо нативных 90–120 FPS (7 реальных узких мест)

При 90 Гц бюджет одного кадра составляет **11.1 мс** (при 120 Гц — **8.3 мс**). В текущем коде сразу семь накладывающихся друг на друга факторов стабильно выбивают главный поток за 20–25 мс на кадр во время скролла:

### Узкое место №1 (критическое): Сборка без оптимизаций (`opt-level = 0`)
- **Где:** `meson setup _build -Dprofile=development` собирает Rust в профиле `dev` (`opt-level = 0`, без инлайнинга, с проверками переполнения).
- **Влияние:** декодирование изображений в `image` crate (чистый Rust JPEG/PNG/WebP), `utils::parse_formatted_text`, GObject-биндинги и ресайклинг `GtkListView` работают в **5–15 раз медленнее**, чем с оптимизациями.
- **Фикс:** добавить в `Cargo.toml` профиль быстрой разработки с оптимизированными зависимостями:
  ```toml
  [profile.dev]
  opt-level = 1

  [profile.dev.package."*"]
  opt-level = 3
  ```
  А для релизного/боевого тестирования собирать с `opt-level = 3` (и тонким LTO `lto = "thin"` для быстрой пересборки).

### Узкое место №2 (критическое): Синхронное чтение и декодирование аватаров на главном потоке + отсутствие кэша текстур
- **Где:**
  - [src/ui/components/avatar.rs](../src/ui/components/avatar.rs#L188-L190) и [L255](../src/ui/components/avatar.rs#L255): `gdk::Texture::from_filename(&file.local.path)` вызывается **синхронно прямо в главном потоке GTK** при каждом `set_item()`!
  - [src/ui/session/content/message_row/photo.rs](../src/ui/session/content/message_row/photo.rs#L176-L180): синхронный `base64_decode` + `gdk::Texture::from_bytes` для `minithumbnail` на главном потоке, а затем `load_photo` каждый раз заново декодирует полноразмерное фото в несжатый RGBA без кэша и без даунскейла до размера превью (`<= 400×350 * scale_factor`).
- **Влияние:** при прокрутке группового чата или списка чатов за один кадр перебиндивается 5–15 строк → 5–15 синхронных `open()/read()/libjpeg` в главном потоке = мгновенный дроп с 90 FPS до 30–40 FPS. Одна и та же аватарка перечитывается с диска десятки раз.
- **Фикс:**
  1. Ввести централизованный **`TextureCache`** (на базе `lru` или `HashMap` с бюджетом по байтам, например 64–128 МБ, ключ `(file_id, target_w, target_h)`) в `ClientStateSession` / глобальном сервисе.
  2. Полностью убрать синхронный `gdk::Texture::from_filename` из главного потока — декодировать в `gio::spawn_blocking` (или ограниченном пуле потоков с приоритетом видимых строк), а из кэша отдавать `gdk::Texture` за `O(1)` без I/O.
  3. Для превью фото в ленте (`MessagePhoto`) масштабировать декодированное изображение до отображаемого размера (с учётом `scale_factor`) на фоновом потоке, а оригинал декодировать только в полноэкранном просмотрщике.
  4. Кэшировать декодированные `minithumbnail` по `file_id` и не перевызывать `update_avatar()` / `load_photo()`, если `file_id` виджета не изменился.

### Узкое место №3 (высокое): Устаревший `gsk::GLShader` + попиксельный оверлей-паттерн на Vulkan-рендерере
- **Где:** [src/ui/session/content/background.rs](../src/ui/session/content/background.rs#L142-L227), [src/ui/components/snow.rs](../src/ui/components/snow.rs#L70-L103), логи `Gdk-WARNING: vkAcquireNextImageKHR(): VK_SUBOPTIMAL_KHR`.
- **Причина:**
  1. GTK 4.24 по умолчанию использует **Vulkan-рендерер** (`gsk-vulkan`). `gsk::GLShader` признан deprecated с GTK 4.16 и не работает нативно на Vulkan (падает в `fallback` или в дорогой путь эмуляции/перекомпозиции).
  2. Даже при кэшированном градиенте `Background::snapshot_pattern()` на каждом кадре скролла строит `push_color_matrix` + `push_repeat` по SVG-текстуре (`pattern.svg`) на всю площадь окна **позади** `GtkListView`.
  3. С 24 декабря по 5 января `PaplSnow` вешает `add_tick_callback` с `queue_draw()` на **каждый кадр** с 25-итерационным циклом во фрагментном шейдере.
  4. `messagebubble` в [style.css](../data/resources/style.css#L175-L179) рисует `box-shadow` на каждом пузыре + `border-radius: 15px` + вложенный `overflow: hidden` на медиа.
- **Фикс:**
  1. Полностью удалить `gsk::GLShader` (и `PaplSnow`, либо оставить его выключенным по умолчанию).
  2. Предварительно запекать композицию «градиент + узор» в **одну кэшированную `gdk::Texture`** (пересчёт только при ресайзе окна или смене темы, на CPU в фоне или через нативные GSK-ноды без `GLShader`), либо использовать чистый цвет темы `@view_bg_color` по выбору в настройках.
  3. Проверить поведение `GSK_RENDERER=vulkan` vs `GSK_RENDERER=ngl` на текущей версии Mesa/GNOME (частые `VK_SUBOPTIMAL_KHR` при ресайзе/скролле на Wayland стоит замерить отдельно через Sysprof).
  4. Сделать тени пузырей максимально лёгкими или заменить тонкой 1px обводкой (`border: 1px solid color-mix(...)`), которая в GSK стоит в разы дешевле размытой тени.

### Узкое место №4 (высокое): Разрушение и пересоздание виджетов внутри ресайклинга `GtkListView`
- **Где:**
  - [src/ui/session/content/message_row/mod.rs](../src/ui/session/content/message_row/mod.rs#L269-L274): при переходе строки с чужого сообщения на своё виджет `ui::Avatar` полностью уничтожается (`unparent` + `replace(None)`), а на следующей строке создаётся заново (`ui::Avatar::new()` + парсинг шаблона + создание 2 `SignalGroup`).
  - [src/ui/session/content/message_row/mod.rs](../src/ui/session/content/message_row/mod.rs#L397-L408): при смене типа сообщения в переиспользуемой строке (`Text` ↔ `Photo` ↔ `Document` ↔ `Sticker`) старый `CompositeTemplate` виджет полностью уничтожается и создаётся с нуля прямо во время скролла!
  - [src/ui/session/content/message_row/bubble.rs](../src/ui/session/content/message_row/bubble.rs#L188-L198): для **каждого** сообщения с ответом (`reply_to`) создаётся **новый `ui::MessageReply::new(message)`** и заново запускается асинхронный `chat.fetch_message()` — даже если мы только что прокрутили мимо этого сообщения!
  - [src/ui/session/content/message_row/bubble.rs](../src/ui/session/content/message_row/bubble.rs#L290-L302): `update_indicators_position()` переподвешивает (`remove_overlay` / `unparent` / `set_parent`) `MessageIndicators` туда-сюда между `Overlay` и `MessageLabel`.
- **Фикс:**
  1. `ui::Avatar` в `MessageRow` скрывать через `set_visible(false)` вместо уничтожения/пересоздания.
  2. В `MessageRow` держать небольшой кэш дочерних виджетов по типу контента (или переключать видимые слоты в `gtk::Stack` / кэшировать `MessageText` и `MessagePhoto` внутри строки), чтобы при скролле смешанного чата не инстанцировать `CompositeTemplate` заново.
  3. В `MessageBubble` переиспользовать один экземпляр `MessageReply` (скрывая его `set_visible(false)`, когда ответа нет) + кэшировать превью цитируемого сообщения `(sender_name, preview_text)` на уровне `model::Chat` / `model::Message`.
  4. Перейти с `GtkBuilderListItemFactory` (XML CDATA с выражением `<binding>`) на `gtk::SignalListItemFactory` в Rust с явными `setup` / `bind` / `unbind` / `teardown` — это убирает оверхед `GtkExpression` на каждой ячейке и позволяет чисто ставить на паузу видео/GIF/анимации в `unbind`!

### Узкое место №5 (высокое): Мутация Pango-атрибутов и повторный обход текста внутри `WidgetImpl::measure()`
- **Где:** [src/ui/session/content/message_row/label.rs](../src/ui/session/content/message_row/label.rs#L88-L124).
- **Причина:** метод `measure()` вызывается GTK многократно на один кадр для каждой видимой строки (сначала `Horizontal`, затем `Vertical for_size`). В текущей реализации `MessageLabel::measure()`:
  1. На **каждом** вызове запрашивает `indicators.preferred_size()`.
  2. На **каждом** вертикальном проходе вызывает `is_opposite_text_direction()` → `pango::find_base_dir(&text)`, сканируя весь текст сообщения.
  3. При отличии размера индикаторов вызывает `self.label.set_attributes(...)` **прямо внутри `measure()`**, что инвалидирует PangoLayout и вызывает повторный проход компоновки!
- **Фикс:**
  1. Кэшировать флаг `is_opposite_dir: Cell<bool>` при `set_label()` / `direction_changed()` — убрать `pango::find_base_dir` из `measure()`.
  2. Вычислять ширину/высоту индикаторов и обновлять `pango::AttrShape` только при изменении текста или метки индикатора (а не внутри `measure()`).

### Узкое место №6 (среднее/высокое): Шторм IPC-запросов к TDLib и повторный парсинг при скролле
- **Где:**
  1. [src/ui/session/content/chat_history.rs](../src/ui/session/content/chat_history.rs#L139-L140): `adj.connect_value_changed` вызывает `obj.view_messages()` на **каждый шаг скролла**. Во время быстрого скролла это шлёт десятки `tdlib::functions::view_messages` в секунду (JSON-сериализация + кросс-поточный IPC + SQLite-запись в TDLib).
  2. [src/ui/session/content/message_row/mod.rs](../src/ui/session/content/message_row/mod.rs#L282) → [src/model/message.rs](../src/model/message.rs#L109-L134): при **каждом** появлении сообщения в окне `update_actions()` дёргает `can_be_edited()` / `can_be_deleted_*()`, запуская по одному `tdlib::functions::get_message_properties()` на **каждое** видимое сообщение! При прокрутке 100 сообщений — 100 параллельных TDLib RPC-запросов и 100 `glib::spawn_future_local` задач.
  3. [src/ui/session/content/message_row/text.rs](../src/ui/session/content/message_row/text.rs#L100-L107) & `photo.rs`: `utils::parse_formatted_text()` (UTF-16 цикл + `Regex` в `linkify` + аллокации строк) запускается на каждый `bind`, хотя текст сообщения почти никогда не меняется.
  4. [src/ui/session/content/message_row/indicators.rs](../src/ui/session/content/message_row/indicators.rs#L235-L241): при каждом `bind` создаётся `glib::DateTime::from_unix_utc` + `.to_local()` + `strftime` + `gettext`.
  5. [src/model/client_manager.rs](../src/model/client_manager.rs#L276-L282): поток приёма TDLib на каждый входящий апдейт вызывает `glib::spawn_future(async move { sender.send(...).await })` (лишняя аллокация Future и задача на каждый апдейт вместо простого `sender.send_blocking(...)` на выделенном OS-потоке!).
- **Фикс:**
  1. **Debounce `view_messages`:** накапливать `viewed_message_ids` и отправлять батчем по таймеру (раз в `350–500 мс`) или при остановке скролла / закрытии чата.
  2. **Ленивый `get_message_properties`:** убрать вызов из `set_message()` / `update_actions()` при биндинге строки; запрашивать `get_message_properties` **только в момент открытия контекстного меню** (ПКМ) или при двойном клике, с кэшированием результата на `model::Message`.
  3. **Кэш в `model::Message`:** лениво вычислять и кэшировать `formatted_markup: OnceCell<String>` (инвалидируя при `Update::MessageContent`) и `formatted_time: OnceCell<String>`.
  4. **Поток TDLib:** заменить `glib::spawn_future(sender.send(...))` на `let _ = sender.send_blocking((update, client_id));` (канал unbounded, отправка не блокируется и не создаёт лишних Future-аллокаций).
  5. **Пауза медиа вне экрана:** в `MessageVideo` / `Sticker` останавливать `gtk::MediaFile::pause()` и анимации при `unmap` / `unbind`, а также не запускать автопроигрывание тяжёлых видео автоматически в ленте (только GIF с паузой вне видимой области).

### Узкое место №7 (среднее): Ресайклинг `GtkListView` и загрузка истории
- **Где:** [src/ui/session/content/chat_history.rs](../src/ui/session/content/chat_history.rs#L160-L179).
- **Проблема:** `ReversedListModel` + `GtkListView` без якорной стабилизации при догрузке старых сообщений сверху могут вызывать повторный пересчёт `upper` на нескольких кадрах подряд, пока `GtkListView` измеряет новые элементы переменной высоты.
- **Фикс:** загружать историю порциями по 30–50 сообщений с упреждением (когда до верха остаётся `2.5 × page_size`), вставлять их **одним батчем** (`items_changed` вызывается ровно 1 раз — уже соблюдается в `ChatHistoryModel::append`), и привязывать скролл к стабильному элементу через `gtk::ListView::scroll_to` при необходимости.

---

## 3. План реализации M1 (порядок по максимальному эффекту)

| Шаг | Задача | Ожидаемый эффект |
|---|---|---|
| **1.1** | Починить краш `sidebar/selection.rs:234` (пустая папка) + патч `tdlib-rs` (`missing field background` у `Gift`) + убрать `unimplemented!()` в `reply.rs` и `block_on` / лишние `save_message_as_draft` в `chat_action_bar.rs` | Устранение 100% известных паник при работе с реальным аккаунтом |
| **1.2** | Настроить `[profile.dev]` (`opt-level = 1`, deps `opt-level = 3`) и удобную сборку release/dev-opt в `Cargo.toml` / `src/meson.build` | Мгновенный прирост скорости декодинга и Rust-логики в 3–5× |
| **1.3** | Глобальный `TextureCache` (LRU по памяти) + перевод `Avatar`, `MessagePhoto`, `MiniThumbnail` на 100% асинхронное декодирование с даунскейлом превью | Устранение микрофризов при скролле групп и списка чатов |
| **1.4** | Убрать `gsk::GLShader` из `Background` и `Snow`; запекать фон в одну кэшированную текстуру (или опция чистого фона); облегчить `box-shadow` в `style.css` | Чистый Vulkan/NGL рендеринг, экономия 3–6 мс на каждый кадр |
| **1.5** | Перевести `ChatHistory` на `SignalListItemFactory` (`setup`/`bind`/`unbind`); не уничтожать `Avatar`/`MessageReply`/типовые дочерние виджеты при ресайклинге; пауза GIF/видео при `unbind` | Стабильный frame time без пиков аллокаций GObject |
| **1.6** | Убрать `pango::find_base_dir` и `set_attributes` из `MessageLabel::measure()`; кэшировать Pango markup и время в `model::Message` | Снижение времени `gtk_widget_size_allocate` и Pango layout |
| **1.7** | Debounce `view_messages` (400 мс), ленивый `get_message_properties` (только по ПКМ), `send_blocking` в `start_tdlib_thread` | Снятие IPC-нагрузки на TDLib и главный цикл при быстром скролле |

---

## 4. Методика замеров и критерий готовности (DoD для M1)

Перед закрытием M1 проверить на реальном длинном чате с фото, GIF и группами:

1. **GTK Inspector / визуализация перерисовок:**
   ```bash
   GTK_DEBUG=interactive ./_build/src/telegram-adwaita
   ```
   Вкладка **Visual → FPS / Frame times**: во время быстрого скролла ленты и списка чатов стабильные **85–90 FPS** (на 90 Гц экране) / **115–120 FPS** (на 120 Гц), время кадра `< 11 мс` (цель `< 8 мс`).
2. **Сравнение бэкендов GSK (проверка `VK_SUBOPTIMAL_KHR`):**
   ```bash
   GSK_RENDERER=vulkan ./_build/src/telegram-adwaita
   GSK_RENDERER=ngl ./_build/src/telegram-adwaita
   ```
   Зафиксировать, пропадают ли предупреждения `VK_SUBOPTIMAL_KHR` и где ниже frame time.
3. **Sysprof профилирование:**
   ```bash
   sysprof-cli -- ./_build/src/telegram-adwaita
   ```
   Убедиться, что на главном потоке отсутствуют синхронные файловые/декодирующие вызовы (`gdk_texture_new_from_filename`, `image::*`) и длинные спайки `g_object_new` во время прокрутки.
4. **Отсутствие паник:** переключение между всеми папками (включая пустые), открытие чатов с подарками, каналами, историями, реплаями и ботами проходит без паник и `CRITICAL`-логов.
