# Функциональная спецификация Telegram Desktop (`telegram-adwaita` ↔ TDLib 1.8.61)

Документ фиксирует полный разбор функциональности современного **Telegram Desktop (2025–2026)**, текущее покрытие в `telegram-adwaita` после завершения M0 и точный маппинг каждой подсистемы на **TDLib `1.8.61` (Layer 222 / `tdlib-rs 1.4.0`)** и нативный стек Linux (Rust + GTK 4 + Libadwaita).

> **Принцип разработки:** сначала — быстрый каркас (90–120 FPS) и функциональный паритет с Telegram Desktop; визуальный редизайн отложен на поздний этап (см. [PLAN.md](../PLAN.md)).

---

## 1. Сводная матрица покрытия (Текущее состояние vs Telegram Desktop)

| Подсистема | Текущее состояние в `telegram-adwaita` | Целевое состояние (Telegram Desktop) | Приоритет |
|---|---|---|---|
| **Настройки** | 2 свитча темы + кнопка «Очистить кэш» (`preferences_window.blp`) | Полноценные разделы: Профиль, Уведомления, Приватность/2FA/Сессии, Данные/Прокси, Папки, Язык, Интерфейс, Устройства | **M2** |
| **Базовые сообщения и медиа** | Текст (базовый), фото, GIF, документы, стикеры WebP, карты (заглушка); **видео закомментировано** | Видео, голосовые, видеокружки, аудио, альбомы, просмотрщик медиа, реакции, пины, форумы/топики, опросы, чек-листы, спойлеры/цитаты/код | **M3** |
| **Стикеры и Emoji** | Системный `GtkEmojiChooser` + WebP-стикеры; TGS/WebM — иконка-заглушка; Custom Emoji не рендерятся | TGS (`rlottie`/`thorvg`), WebM (VP9 alpha), Custom Emoji в тексте и реакциях, единый пикер Emoji/Custom/Stickers/GIF, наборы стикеров | **M3** |
| **Боты и Mini Apps** | Только текст/паблики; клавиатуры, команды, inline и WebApp отсутствуют | Команды `/start` и меню, Inline- и Reply-клавиатуры, `@bot` inline-запросы, Deep Links, Web Apps (`WebKitGTK 6.0`), Attach Menu | **M4** |
| **Истории (Stories)** | Не поддерживаются (`MessageReplyTo::Story` вызывает `unimplemented!()`) | Лента историй, полноэкранный просмотрщик, реакции/ответы, публикация, альбомы историй, Live Stories | **M5** |
| **Подарки (Gifts)** | Не поддерживаются (более того, в `tdlib-rs 1.4.0` ломают десериализацию по `missing field background`) | Отображение обычных и коллекционных подарков, каталог/отправка, апгрейд/конвертация в звёзды, витрина и коллекции в профиле | **M5** |
| **Telegram Stars и Premium** | Не поддерживаются (`MessagePaidMedia` → «Unsupported») | Контент за звёзды (`PaidMedia`), платные реакции/сообщения, баланс/транзакции Stars, расшифровка голосовых, перевод, статусы, бусты | **M5** |
| **Звонки и видеочаты** | Не поддерживаются (только сервисная строка `MessageCall`) | 1-on-1 аудио/видеозвонки (E2E), групповые видеочаты, шаринг экрана (Wayland/PipeWire), выбор устройств | **M6** |

---

## 2. Привычные настройки Telegram Desktop (M2)

Сейчас [preferences_window.blp](../src/ui/session/preferences_window.blp) содержит ровно три элемента (тема + очистка кэша). В Telegram Desktop настройки структурированы в 8–10 разделов — в Libadwaita это естественно ложится на многостраничный `Adw.PreferencesDialog` (или `Adw.NavigationSplitView` внутри диалога настроек).

### 2.1. Мой аккаунт / Профиль
- Изменение имени, фамилии, «О себе» (`bio`), `@username`, даты рождения, фото профиля, личного канала, статуса эмодзи (Premium).
- **TDLib API:** `setName`, `setBio`, `setUsername`, `setBirthdate`, `setProfilePhoto`, `deleteProfilePhoto`, `setPersonalChat`, `setEmojiStatus`, `setAccentColor`, `setProfileAccentColor`.

### 2.2. Уведомления и звуки
- Раздельные политики для 3 областей (`NotificationSettingsScope`: личные чаты, группы, каналы): включить/выключить, показ превью текста, звук уведомления, исключения по чатам.
- Счётчик непрочитанных (включать ли заглушённые чаты, считать сообщения vs чаты), системные уведомления (`org.freedesktop.Notifications` / `gio::Notification`), звук новых сообщений.
- **TDLib API:** `getScopeNotificationSettings`, `setScopeNotificationSettings`, `getChatNotificationSettingsExceptions`, `getSavedNotificationSounds`, `addSavedNotificationSound`, `resetAllNotificationSettings`.

### 2.3. Конфиденциальность и безопасность
- Правила приватности (`UserPrivacySetting`): номер телефона, время захода, фото профиля, пересылка сообщений, звонки, приглашения в группы, голосовые сообщения, дата рождения, био, подарки (`getUserPrivacySettingRules` / `setUserPrivacySettingRules`).
- Настройки чтения и новых чатов (`getReadDatePrivacySettings` / `setReadDatePrivacySettings`, `getNewChatPrivacySettings` / `setNewChatPrivacySettings`).
- Чёрный список (`getBlockedMessageSenders`, `setMessageSenderBlockList`).
- Облачный пароль 2FA (`getPasswordState`, `setPassword`, `setRecoveryEmailAddress`, `createTemporaryPassword`).
- Локальный код-пароль приложения (локальное шифрование / блокировка UI по таймеру).
- Активные сессии / устройства: список устройств, отзыв одной или всех остальных сессий, запрет звонков/секретных чатов на устройстве, TTL неактивных сессий (`getActiveSessions`, `terminateSession`, `terminateAllOtherSessions`, `confirmSession`, `toggleSessionCanAcceptCalls`, `setInactiveSessionTtl`).
- Срок автоудаления аккаунта (`getAccountTtl`, `setAccountTtl`) и глобальный таймер автоудаления сообщений (`getDefaultMessageAutoDeleteTime`, `setDefaultMessageAutoDeleteTime`).
- Passkeys (вход по аппаратному ключу / системному провайдеру в новых слоях TDLib).

### 2.4. Данные и хранилище
- Детальная статистика кэша по типам файлов и по конкретным чатам (`getStorageStatistics`, `getStorageStatisticsFast`, `optimizeStorage` с настройкой максимального размера кэша и TTL хранения файлов).
- Автозагрузка медиа (отдельно фото / видео / файлы, лимит размера) — `getAutoDownloadSettingsPresets`, `setAutoDownloadSettings`.
- Архивация и заглушение новых чатов от не-контактов (`getArchiveChatListSettings`, `setArchiveChatListSettings`).
- Прокси (SOCKS5, HTTP, MTProto): добавление, редактирование, включение, пинг, проверка (`getProxies`, `addProxy`, `editProxy`, `enableProxy`, `disableProxy`, `removeProxy`, `pingProxy`, `testProxy`).
- Папка загрузок по умолчанию и политика сохранения файлов (GSettings).

### 2.5. Папки чатов (Chat Folders)
- Создание, редактирование, переупорядочивание, удаление папок, расшариваемые папки по ссылке (`getChatFolder`, `createChatFolder`, `editChatFolder`, `deleteChatFolder`, `reorderChatFolders`, `getRecommendedChatFolders`, `createChatFolderInviteLink`, `checkChatFolderInviteLink`, `addChatFolderByInviteLink`).

### 2.6. Внешний вид и поведение чата
- Светлая / тёмная / системная тема, выбор акцентного цвета и фона чата (`getBackgrounds`, `setBackground`, `getChatThemes`).
- Масштаб интерфейса / размер шрифта сообщений, плотность списка, 24-часовой формат времени, отключение анимаций / автопроигрывания GIF и стикеров (критично для производительности и энергосбережения).
- Отправка по `Enter` vs `Ctrl+Enter`, автозамена текстовых смайлов, проверка орфографии.

### 2.7. Язык и перевод
- Выбор языка интерфейса (`getLocalizationTargetInfo`, `setOption("language_pack_id", ...)`).
- Настройки кнопки перевода сообщений и автоперевода чатов (для Premium: `toggleChatHasProtectedContent` / `translateMessageText` / `setOption("language_pack_id")`).

### 2.8. Звонки и мультимедиа (для M6)
- Выбор микрофона, динамиков, камеры через PipeWire / GStreamer device monitor, тест микрофона, настройка эхоподавления и шумоподавления, политика P2P в звонках.

### 2.9. Продвинутые настройки и мультиаккаунт
- Управление аккаунтами (переключение, добавление до 3/4 с Premium, выход), системный трей / сворачивание в фон (StatusNotifierItem / XDG Background Portal), выбор рендерера/аппаратного ускорения, экспорт логов диагностики.

---

## 3. Стикеры, GIF и Emoji (M3)

### 3.1. Три формата стикеров в Telegram
В `tdlib::enums::StickerFormat`:
1. **`Webp` (статические):** уже декодируются через `image` crate (нужно добавить LRU-кэш `gdk::Texture` по `file_id`).
2. **`Tgs` (анимированные векторные Lottie в gzip):**
   - Сейчас заглушка `face-smile-symbolic` в [sticker.rs](../src/ui/components/sticker.rs).
   - **Решение для Linux/Rust:** локальный крейт `crates/gtk-rlottie` (обновлённый форк `gtk-rlottie-rs` под `gtk4 0.11`, линкуется с системным `rlottie-devel`) **либо** `thorvg` (C++ библиотека с отличной поддержкой Lottie/SVG и меньшим числом багов на новых TGS) + растрирование кадров в фоновом пуле потоков с кэшированием `gdk::Texture` и паузой анимации, когда виджет вне экрана (`unmap`).
3. **`Webm` (видеостикеры VP9 с альфа-каналом):**
   - **Решение для Linux/Rust:** декодирование через **GStreamer** (`gstreamer` + `gstreamer-video` + `gtk4paintablesink` из `gst-plugin-gtk4` или декодер VP9 с сохранением альфы) — важно: `gtk::MediaFile` по умолчанию не гарантирует корректную прозрачность VP9-alpha на всех бэкендах, поэтому для WebM-стикеров лучше контролируемый GStreamer pipeline с `RGBA` текстурой и автопаузой при `unmap`.

### 3.2. Custom Emoji (кастомные эмодзи Telegram Premium)
- В тексте приходят как `tdlib::enums::TextEntityType::CustomEmoji(TextEntityTypeCustomEmoji { custom_emoji_id })`.
- Загрузка данных: пакетный вызов `tdlib::functions::get_custom_emoji_stickers(vec![ids...], client_id)` → возвращает `Vec<Sticker>` (обычно TGS/WebM/WebP 20×20px) + глобальный кэш `HashMap<i64, CustomEmojiAsset>`.
- **Рендеринг внутри текста (`MessageLabel`):**
  - Вместо одного `GtkLabel` с простым Pango markup: вставляем `U+FFFC` (`OBJECT_REPLACEMENT_CHARACTER`) с `pango::AttrShape` размером `line_height × line_height` (как уже сделано в `MessageLabel` для индикаторов времени!) и рисуем кэшированные кадры кастомных эмодзи прямо в `WidgetImpl::snapshot()` по координатам `pango::Layout::index_to_pos()` — **нулевой оверхед на дочерние виджеты**, 90+ FPS даже на сообщениях с 20 эмодзи!
- **Статусы эмодзи (`EmojiStatus`):** рядом с именем пользователя/чата в шапке, профиле и списке чатов.

### 3.3. Единый пикер (Emoji / Custom Emoji / Стикеры / GIF)
- Вкладки: **Эмодзи** (стандартные + недавние + наборы Custom Emoji), **Стикеры** (недавние, избранные, установленные паки, поиск по эмодзи/тексту, предпросмотр трендовых паков), **GIF** (сохранённые анимации + поиск через `@gif`).
- **TDLib API:** `getInstalledStickerSets`, `getArchivedStickerSets`, `getTrendingStickerSets`, `getRecentStickers`, `getFavoriteStickers`, `getStickerSet`, `changeStickerSet`, `searchStickers`, `getStickers`, `getSavedAnimations`, `addSavedAnimation`, `removeSavedAnimation`, `getCustomEmojiStickers`, `getEmojiCategories`.
- Отправка: `InputMessageContent::InputMessageSticker`, `InputMessageAnimation`, предпросмотр стикерпака по клику на стикер в чате (`Adw.Dialog` с сеткой стикеров и кнопкой «Добавить набор»).

---

## 4. Взаимодействие с ботами и Mini Apps (M4)

Почему сейчас «работают только паблики» и нельзя нормально пользоваться ботами:
1. В `model::Message` не хранится поле `reply_markup` (`Option<tdlib::enums::ReplyMarkup>`), и ни `MessageRow`, ни `ChatActionBar` его не отрисовывают.
2. Не загружается `UserFullInfo.bot_info` (описание бота, список команд `BotCommand`, кнопка меню `BotMenuButton`).
3. Нет кнопки **«Запустить» (`Start`)** для нового диалога с ботом (`sendBotStartMessage`).
4. Не поддерживаются inline-запросы (`@bot ...`), deep links (`t.me/bot?start=...`) и Telegram Mini Apps (WebView).

### 4.1. Команды ботов и кнопка «Start»
- При открытии чата с ботом (`UserType::Bot`) запрашивать `getUserFullInfo(user_id)` → `bot_info`:
  - `commands: Vec<BotCommand>` → кнопка «Меню» (`/` или `BotMenuButton`) слева от поля ввода в `ChatActionBar` + автодополнение при наборе `/`.
  - Если история пуста или передан `start_parameter` из deep link — показывать кнопку **«Запустить»** (`sendBotStartMessage(bot_user_id, chat_id, parameter)`).
  - Кликабельные `/command` (`TextEntityType::BotCommand`) в тексте сообщений — клик сразу отправляет команду в чат.

### 4.2. Inline-клавиатуры под сообщениями (`ReplyMarkup::InlineKeyboard`)
- Хранить `reply_markup: RefCell<Option<BoxedReplyMarkup>>` в `model::Message` (обновляется через `Update::MessageEdited` / `Update::MessageContent` / `Update::ChatReplyMarkup`).
- Под `MessageBubble` рендерить сетку строк кнопок (`Vec<Vec<InlineKeyboardButton>>`), поровну деля ширину пузыря.
- Обработка всех типов `tdlib::enums::InlineKeyboardButtonType`:
  - `Callback { data }` → `getCallbackQueryAnswer(chat_id, message_id, CallbackQueryPayload::Data)` → показать toast (`text`) / alert (`show_alert`) / открыть `url`.
  - `CallbackWithPassword { data }` → запрос 2FA-пароля и отправка `CallbackQueryPayload::DataWithPassword`.
  - `Url { url }` → подтверждение и открытие внешней ссылки либо обработка внутренней `t.me`/`tg://` ссылки.
  - `LoginUrl { id, url, forward_text }` → `getLoginUrlInfo` → диалог авторизации → `getLoginUrl`.
  - `WebApp { url }` → запуск Mini App (`openWebApp` / `getWebAppUrl`).
  - `SwitchInline { query, target_chat }` → выбор чата (или текущий чат) и вставка `@bot_username query` в композер.
  - `CopyText { text }` → копирование в буфер обмена + toast.
  - `User { user_id }` → открытие профиля пользователя.
  - `Buy` → открытие формы оплаты инвойса (`getPaymentForm`).
  - `CallbackGame` → запуск HTML5-игры бота.

### 4.3. Reply-клавиатуры (`ReplyMarkup::ShowKeyboard`, `RemoveKeyboard`, `ForceReply`)
- Следить за `Chat.reply_markup_message_id` (`Update::ChatReplyMarkup`).
- Если у чата активен `ReplyMarkup::ShowKeyboard`: показывать панель-переключатель клавиатуры бота под `ChatActionBar` с кнопками `KeyboardButtonType`:
  - `Text` → отправка текста кнопки;
  - `RequestPhoneNumber` / `RequestLocation` → диалог подтверждения и отправка контакта/геолокации;
  - `RequestPoll` → создание опроса;
  - `RequestUsers` / `RequestChat` → пикер пользователей/чатов (`shareUsersWithBot` / `shareChatWithBot`);
  - `WebApp` → запуск Mini App с передачей результата через `sendWebAppData`.
- `ForceReply` → автоматический перевод `ChatActionBar` в режим ответа на сообщение бота.

### 4.4. Inline-боты (`@botname query`)
- Когда текст в `MessageEntry` начинается с `@username `:
  1. Разрешить бота через `searchPublicChat(username)` (проверить `UserType::Bot(bot)` и `bot.inline_query_placeholder`).
  2. С debounce (250–300 мс) вызывать `getInlineQueryResults(bot_user_id, chat_id, user_location, query, offset)`.
  3. Показать всплывающую панель результатов над композером (список статей/контактов или сетка фото/GIF/стикеров).
  4. При выборе результата — вызвать `sendInlineQueryResultMessage(chat_id, topic_id, reply_to, options, query_id, result_id, hide_via_bot)`.

### 4.5. Telegram Mini Apps / Web Apps (WebKitGTK 6.0)
- **Стек на Linux:** `webkitgtk-6.0` (GTK 4 + libsoup 3, есть в репозиториях Fedora 45: `webkitgtk6.0-devel`) + Rust-крейт `webkit6`. Вынести за опциональную фичу `webapps` (включённую по умолчанию при наличии `webkitgtk-6.0`).
- **Окно Mini App:** отдельное ресайзабельное `Adw.Window` / `Adw.Dialog` с шапкой (название бота, кнопка «Назад» по событиям `web_app_setup_back_button`, меню: перезагрузить, открыть настройки бота, закрыть).
- **TDLib жизненный цикл:**
  - Запуск из меню бота / кнопки / ссылки / Attach Menu: `openWebApp`, `getMainWebApp`, `getWebAppLinkUrl`, `getWebAppUrl`, `getAttachmentMenuBot`.
  - При закрытии окна обязательно вызывать `closeWebApp(web_app_launch_id)`.
- **JS Bridge (`window.TelegramWebviewProxy.postEvent(eventType, eventData)`):**
  - Через `webkit6::UserContentManager::register_script_message_handler` прокидывать события из JS в Rust:
    - `web_app_ready`, `web_app_close`, `web_app_expand`;
    - `web_app_set_header_color`, `web_app_set_background_color`;
    - `web_app_setup_main_button`, `web_app_setup_secondary_button`, `web_app_setup_back_button`;
    - `web_app_open_link`, `web_app_open_tg_link`, `web_app_open_invoice`;
    - `web_app_data_send` (`sendWebAppData`), `web_app_invoke_custom_method` (`sendWebAppCustomRequest`);
    - `web_app_request_theme` (передача текущих цветов Adwaita через `Telegram.WebView.receiveEvent('theme_changed', ...)`), `web_app_request_viewport`, `web_app_request_write_access` (`allowBotToSendMessages`), `web_app_request_clipboard` / `web_app_biometry_*` / `web_app_haptic_feedback`.
  - Разрешения WebKitGTK (`permission-request` сигнал): камера, микрофон, геолокация, скачивание файлов (`checkWebAppFileDownload`) — всегда с явным диалогом подтверждения пользователя.

### 4.6. Deep Links (`tg://` и `t.me/...`)
- Единый роутер внутренних ссылок через `tdlib::functions::get_internal_link_type(url)`:
  - открытие чатов/каналов/сообщений, запуск ботов с `?start=` / `?startapp=`, присоединение к группам/папкам, открытие стикерпаков, прокси, бустов, подарков, историй и инвойсов.

---

## 5. Истории (Stories), Подарки (Gifts), Stars и Telegram Premium (M5)

### 5.1. Истории (Stories, Story Albums, Live Stories)
- **Горизонтальная лента историй** вверху сайдбара (сворачиваемая при скролле, как в Telegram Desktop):
  - Загрузка: `loadActiveStories(StoryList::Main)`, обработка `Update::ChatActiveStories`, `Update::Story`, `Update::StoryDeleted`, `Update::StoryListChatCount`.
  - Индикатор-кольцо вокруг аватара в списке чатов и профилях (`has_unread_stories`, зелёное кольцо для близких друзей).
- **Полноэкранный просмотрщик историй:**
  - Прогресс-бары по сегментам, пауза по удержанию, переключение стрелками `←`/`→`, отображение `StoryContent::Photo` / `Video` / `Live` / `Unsupported`.
  - Интерактивные области (`StoryArea`: локация, ссылка, реакция, погода, предложенная реакция, упоминание).
  - Учёт просмотров: `openStory(story_poster_chat_id, story_id)` / `closeStory(...)`, список зрителей и реакций для своих историй (`getStoryInteractions`, `getChatStoryInteractions`), быстрые реакции (`setStoryReaction`), ответ сообщением (`InputMessageReplyTo::Story`), стелс-режим (`activateStoryStealthMode`).
  - Карточка `MessageStory` в ленте чата (пересланные истории и ответы на истории — убрать `unimplemented!()` в `reply.rs:118`!).
- **Публикация и альбомы:** `canPostStory`, `postStory`, `editStory`, `deleteStory`, архив и закреплённые истории в профиле (`getChatPostedToChatPageStories`, `getChatArchivedStories`), альбомы историй (`getChatStoryAlbums`, `createStoryAlbum`, `addStoryAlbumStories`).
- **Live Stories:** просмотр прямых трансляций в историях (`startLiveStory`, донаты/реакции `addPendingLiveStoryReaction`, `getLiveStoryTopDonors`).

### 5.2. Подарки (Star Gifts, Collectible / Upgraded Gifts)
- **Сначала починить десериализацию в `tdlib-rs`!** (См. [PERFORMANCE_OPTIMIZATION.md](PERFORMANCE_OPTIMIZATION.md#12-десериализация-tdlib-rs-140-missing-field-background) — без этого сообщения с подарками падают с `missing field background`).
- **Сообщения в чате:**
  - `MessageGift` — карточка подарка со стикером, текстом поздравления, стоимостью в звёздах и кнопками «Показать в профиле» / «Обменять на звёзды» (`sellGift`) / «Улучшить» (`upgradeGift` / `buyGiftUpgrade`).
  - `MessageUpgradedGift` — коллекционный подарок (NFT/TON-подарок) с фоном (`GiftBackground` / backdrop), моделью, символом, номером экземпляра (`number / total_upgraded_count`), редкостью и деталями.
  - `MessageUpgradedGiftPurchaseOffer`, `MessageUpgradedGiftPurchaseOfferRejected`, `MessageRefundedUpgradedGift`, `MessageGiftedPremium`, `MessagePremiumGiftCode`.
- **Магазин и отправка подарков:**
  - `getAvailableGifts`, `canSendGift`, `sendGift`, превью апгрейда `getGiftUpgradePreview`, аукционы `getGiftAuctionState` / `openGiftAuction`.
- **Вкладка «Подарки» в профиле пользователя/канала:**
  - `getReceivedGifts`, переключение видимости в профиле (`toggleGiftIsSaved`), закрепление, передача другому пользователю, коллекции подарков (`getGiftCollections`, `createGiftCollection`, `addGiftCollectionGifts`).

### 5.3. Telegram Stars (⭐) и платный контент
- **Контент за звёзды в чатах и каналах (`MessagePaidMedia`):**
  - Сейчас падает в заглушку «This message is unsupported».
  - Состояние «заблокировано»: размытый превью-коллаж (`PaidMedia::Preview` с `minithumbnail`), оверлей-кнопка `⭐ Unlock for N Stars` → диалог подтверждения оплаты → `getPaymentForm(InputInvoice::Message)` / покупка звёздами → обновление контента на `PaidMedia::Photo` / `Video`.
  - Отправка платного медиа в каналах (`InputMessageContent::InputMessagePaidMedia`).
- **Платные реакции и платные сообщения:**
  - `ReactionType::Paid` — счётчик звёздных реакций под постом, топ отправителей, добавление через `addPendingPaidMessageReaction` + `commitPendingPaidMessageReactions` (с 5-секундной отменой).
  - Платные личные сообщения (`incoming_paid_message_star_count`, `outgoing_paid_message_star_count`, `MessageSendOptions.paid_message_star_count`, `MessagePaidMessagePriceChanged`, `MessagePaidMessagesRefunded`, `allowUnpaidMessagesFromUser`).
- **Баланс и история Stars (в Настройках):**
  - Отображение баланса (`Update::OwnedStarCount`), список транзакций (`getStarTransactions`), подписки за звёзды (`getStarSubscriptions`, `editStarSubscription`), доход от каналов/подарков (`getChatRevenueWithdrawalUrl`, `getPaidMessageRevenue`), покупка звёзд через `@PremiumBot` / Fragment / инвойсы.
- **Розыгрыши (Giveaways):**
  - Карточки `MessageGiveaway`, `MessageGiveawayWinners`, `MessageGiveawayCompleted`, `MessageGiveawayPrizeStars`.

### 5.4. Telegram Premium
- Распознавание статуса `User.is_premium` и бейдж Premium / `EmojiStatus`.
- **Расшифровка голосовых и видеокружков:** кнопка `→A` рядом с голосовым/кружком → `recognizeSpeech(chat_id, message_id)` + `Update::SpeechRecognitionTrial` (для обычных пользователей — бесплатные квоты, для Premium — безлимит).
- **Перевод сообщений и чатов:** пункт «Перевести» в контекстном меню (`translateMessageText`), панель перевода всего чата (`toggleChatIsTranslatable`, `translateText`), ИИ-суммаризация длинных постов (`summarizeMessage`).
- **Бусты каналов и уровни:** просмотр статуса бустов (`getChatBoostStatus`, `getChatBoostLevelFeatures`), кнопка «Проголосовать / Буст» (`boostChat`, `getAvailableChatBoostSlots`), карточка `MessageChatBoost`.
- **Бизнес-функции и лимиты:** отображение `business_info` в профиле, автоответы/быстрые ответы, расширенные лимиты папок/пинов/аккаунтов (`getPremiumLimit`, `getPremiumFeatures`).

---

## 6. Звонки и групповые видеочаты (M6)

### 6.1. Почему TDLib недостаточно одного
TDLib отвечает **только за MTProto-сигналинг** (создание вызова, обмен ключами E2E, эмодзи-верификация `emojis`, ICE/WebRTC signaling payloads), но **не содержит медиа-движка**. Медиа (кодирование Opus/VP8/VP9/H.264/AV1, эхоподавление AEC, jitter buffer, шифрование MTProto/DTLS-SRTP) реализует отдельная библиотека.

### 6.2. Архитектура VoIP-стека на Linux (Rust + GTK 4)
1. **Сигналинг (`src/model/call.rs`):**
   - 1-on-1 звонки: `createCall`, `acceptCall`, `sendCallSignalingData`, `discardCall`, `sendCallRating`, `Update::Call` (`CallState::Pending`, `ExchangingKeys`, `Ready`, `HangingUp`, `Discarded`, `Error`).
   - Групповые звонки / видеочаты: `createVideoChat`, `joinVideoChat` / `createGroupCall`, `joinGroupCall`, `toggleGroupCallParticipantIsMuted`, `startGroupCallScreenSharing`, `Update::GroupCall`, `Update::GroupCallParticipant`.
2. **Медиа-движок (`tgcalls` / `ntgcalls` на базе `libwebrtc`):**
   - Наиболее прагматичный путь для Rust-клиента — интеграция **`ntgcalls`** (официально поддерживаемая C++/WebRTC-обёртка над `tgcalls` с биндингами, включая Rust-крейт `ntgcalls`, поддерживающая 1-on-1 звонки, групповые видеочаты и трансляции; альтернатива — прямая C++-прослойка к `TelegramMessenger/tgcalls` с `libtg_owt` как в Telegram Desktop и Quill).
   - Вынести за Cargo feature `calls` (с отдельной сборкой / предсобранной `libntgcalls.so` / `libtgcalls`), чтобы не утяжелять базовую сборку.
3. **Аудио/Видео ввод-вывод на Fedora / Wayland:**
   - **Аудио:** PipeWire (нативный backend или PulseAudio-совместимый слой PipeWire) + WebRTC AEC/AGC/NS.
   - **Камера и захват экрана (Wayland):** `ashpd` (`xdg-desktop-portal` Camera & ScreenCast portals) → передача PipeWire FD/node в WebRTC/GStreamer.
   - **Отрисовка видео в GTK 4:** кадровый колбэк из `ntgcalls` (`I420`/`RGBA`) → загрузка в `gdk::MemoryTexture` / `gdk::GLTexture` и показ внутри `gtk::Picture` в отдельном окне звонка (`Adw.Window`: 4 эмодзи E2E-проверки, статус сигнала, mute/camera/screenshare/hangup, сетка участников для видеочата).

---

## 7. Базовый функционал мессенджера (M3 — закрытие критических пробелов)

Помимо перечисленных выше крупных подсистем, аудит [src/ui/session/content/message_row/mod.rs](../src/ui/session/content/message_row/mod.rs) выявил критические пробелы в базовых сообщениях:

1. **Видео (`MessageVideo`):** в `message_row/mod.rs:340` буквально закомментировано (`/*| MessageContent::MessageVideo(_)*/`) — из-за этого все видео сейчас отображаются как «This message is unsupported»! Нужно включить, перевести на превью + ручной/опциональный запуск (без автопроигрывания всех видео в ленте) и полноэкранный плеер.
2. **Голосовые (`MessageVoiceNote`) и видеокружки (`MessageVideoNote`):**
   - Воспроизведение через GStreamer (Opus/OGG и MP4), отрисовка `waveform`, скорость 1×/1.5×/2×, кнопка расшифровки (`recognizeSpeech`), запись с микрофона (PipeWire → GStreamer `opusenc` → `InputMessageVoiceNote`).
3. **Аудио (`MessageAudio`):** компактная карточка трека с обложкой и единым верхним мини-плеером.
4. **Реакции на сообщения:**
   - Хранение `MessageInteractionInfo.reactions` (`Vec<MessageReaction>`), отрисовка чипов под пузырём, быстрый выбор реакции (`getMessageAvailableReactions`, `addMessageReaction`, `removeMessageReaction`).
5. **Медиа-альбомы (`media_album_id`):** группировка сообщений с одинаковым `media_album_id != 0` в единую сетку внутри одного элемента истории.
6. **Полноэкранный медиа-просмотрщик:** открытие фото и видео по клику, зум, листание по медиа чата (`searchChatMessages` с `SearchMessagesFilter::PhotoAndVideo`), сохранение, пересылка.
7. **Закреплённые сообщения:** плашка под шапкой чата (`getChatPinnedMessage`, `pinChatMessage`, `unpinChatMessage`, переход к сообщению).
8. **Форумы и топики супергрупп:** проверка `Supergroup.is_forum` / `Chat.view_as_topics`, список топиков (`getForumTopics`), история топика (`getForumTopicHistory`, передача `MessageTopic::Forum(topic_id)` в `sendMessage` / `setChatDraftMessage`).
9. **Опросы (`MessagePoll`), чек-листы (`MessageChecklist`), контакты (`MessageContact`), кости (`MessageDice`):** полноценные интерактивные карточки (`setPollAnswer`, `stopPoll`, `markChecklistTasksAsDone`).
10. **Форматирование текста (`src/utils.rs`):** добавить поддержку `Spoiler`, `BlockQuote`, `ExpandableBlockQuote`, `PreCode` (отдельный блок с подсветкой языка и кнопкой «Копировать»), `CustomEmoji`, `MentionName`, `BankCardNumber`, `DateTime`.
11. **Контекстное меню и массовые действия:** копирование текста/ссылки на сообщение (`getMessageLink`), пересылка (`forwardMessages` + пикер целевого чата), мультивыбор сообщений, поиск внутри текущего чата (`searchChatMessages`, `Ctrl+F`), отправка любых файлов (сейчас `select_file` в `chat_action_bar.rs:488` ограничен только `image/png` и `image/jpeg`!).
