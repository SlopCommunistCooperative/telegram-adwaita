# Визуальные референсы macOS Telegram-клиентов

В папке [`docs/references/`](references/) собраны актуальные скриншоты современных Telegram-клиентов под macOS (2025–2026) как ориентир для редизайна `telegram-adwaita` на базе **GTK 4 + Libadwaita**.

---

## 1. Официальный Telegram for macOS (`TelegramSwift`, дизайн macOS Tahoe / Liquid Glass)

**Файлы:**
- [`references/telegram-macos-1-fast.webp`](references/telegram-macos-1-fast.webp) — светлая тема, личный чат, сторис, плавающий таббар и композер
- [`references/telegram-macos-2-powerful.webp`](references/telegram-macos-2-powerful.webp) — тёмная тема, группа, стикеры, плавающие капсулы шапки
- [`references/telegram-macos-4-secure.webp`](references/telegram-macos-4-secure.webp) — тёмная тема, секретный чат, медиа со спойлером, просвечивание ленты под композером
- [`references/telegram-macos-6-cloud.webp`](references/telegram-macos-6-cloud.webp) — светлая тема, медиа/документы/аудио, прокрутка фото под плавающей шапкой

### Ключевые визуальные приёмы (что берём за главный ориентир)
1. **Окно без отдельного titlebar.** Светофор / кнопки управления окном встроены прямо в верхнюю строку интерфейса — нет лишней «мёртвой» полосы заголовка над приложением.
2. **Плавающая шапка чата в виде двух капсул (floating glass pills):**
   - слева — вытянутая капсула с аватаром, названием чата и статусом (`last seen` / число участников);
   - справа — компактная капсула с кнопками действий (поиск, меню, звонок).
   - Контент чата (фото, пузыри) **уходит прямо под шапку**, а не обрезается жёсткой линией (хорошо видно в `telegram-macos-6-cloud.webp`).
3. **Плавающий нижний композер из 3 капсул:**
   - круглая кнопка вложения слева;
   - широкая капсула поля ввода с кнопкой эмодзи внутри справа;
   - круглая кнопка отправки / микрофона справа;
   - лента сообщений уходит под композер (`telegram-macos-4-secure.webp`), а кнопка скролла вниз (`⌄`) — отдельная плавающая круглая кнопка над композером.
4. **Сайдбар с воздухом:**
   - поисковая строка `Search (⌘K)` в мягкой скруглённой капсуле;
   - компактные горизонтальные вкладки папок с числовыми бейджами;
   - активный чат выделен скруглённой плашкой с отступами от краёв, а не прямоугольником во всю ширину;
   - внизу сайдбара — плавающая капсула навигации поверх списка чатов.

### Как переносим это на Libadwaita (без костылей)
| Элемент Telegram macOS | Реализация в GTK 4 / Libadwaita (`1.8+`) |
|---|---|
| Единое окно без рамки | `Adw.ApplicationWindow` + `Adw.NavigationSplitView` (нативные CSD) |
| Прокрутка чата под шапкой и композером | `Adw.ToolbarView` с `extend-content-to-top-edge: true` и `extend-content-to-bottom-edge: true` |
| Плавающие полупрозрачные капсулы | `Gtk.Box` с CSS-классом `.floating-pill` (`border-radius: 9999px`, `background-color: alpha(@window_bg_color, 0.86)`, тонкая обводка и мягкая `box-shadow`) |
| Плавающий таббар внизу сайдбара | `Gtk.Overlay` поверх `Gtk.ScrolledWindow` списка чатов + `.floating-pill` |
| Кнопки окна слева/справа | Стандартный `Adw.HeaderBar` (или `Gtk.WindowControls`), автоматически уважающий системную раскладку GNOME/Budgie |

> **Заметка о Liquid Glass на Linux:** GTK 4 не даёт нативного кросс-композиторного `backdrop-filter: blur(...)` с преломлением, как AppKit/SwiftUI на macOS Tahoe. Вместо хрупких шейдеров используем чистую **полупрозрачную подложку (`alpha(...)`) + аккуратную обводку 1px + мягкую тень + градиентный fade краёв ленты** — это выглядит нативно, не тормозит и одинаково хорошо работает на Budgie, GNOME, Wayland и X11.

---

## 2. Quill (Rust + GPUI, macOS-рендер)

**Файлы:**
- [`references/quill-macos-chat-dark.webp`](references/quill-macos-chat-dark.webp) — тёмная тема, группа, закреплённое сообщение, превью ссылки
- [`references/quill-macos-chat-light.webp`](references/quill-macos-chat-light.webp) — светлая тема, общий баланс контраста
- [`references/quill-macos-channel-light.webp`](references/quill-macos-channel-light.webp) — канал, фотопосты, счётчики просмотров и чипы реакций
- [`references/quill-macos-reactions-light.webp`](references/quill-macos-reactions-light.webp) — объединённый поповер реакций + контекстное меню сообщения
- [`references/quill-macos-viewer-dark.webp`](references/quill-macos-viewer-dark.webp) — полноэкранный просмотрщик медиа

### Что берём из Quill
- **Поповер реакций над контекстным меню** (`quill-macos-reactions-light.webp`): сетка быстрых эмодзи прямо над списком действий (Reply, Copy, Forward, Delete) — очень удобно для десктопа с мышью.
- **Оформление превью ссылок и ответов:** вертикальная акцентная полоса слева, чёткая иерархия заголовка/описания/картинки.
- **Плашка закреплённого сообщения:** лаконичная тонкая строка под шапкой с кнопкой закрытия/перехода.
- **Просмотрщик медиа (`quill-macos-viewer-dark.webp`):** затемнённый фон, зум, скачивание, пересылка.

### Что НЕ берём из Quill
- Отдельную верхнюю полосу `Quill` (titlebar над всем окном) — именно от неё мы избавляемся через Libadwaita CSD.

---

## 3. FinchGram (Rust + Slint, macOS-клиент)

**Файлы:**
- [`references/finchgram-macos-workbench-dark.png`](references/finchgram-macos-workbench-dark.png) — тёмный power-user layout (вертикальный rail + вкладки чатов)
- [`references/finchgram-macos-workbench-light.png`](references/finchgram-macos-workbench-light.png) — светлый workbench layout
- [`references/finchgram-macos-broadsheet-light.png`](references/finchgram-macos-broadsheet-light.png) — светлый broadsheet layout с боковым переключателем аккаунтов (`⌘1`, `⌘2`, `⌘3`)

### Что берём из FinchGram
- **Хоткеи переключения аккаунтов (`Ctrl+1`..`Ctrl+9`)** и компактные бейджи упоминаний `@` рядом со счётчиком непрочитанных.
- **Подсказки хоткеев в композере и поиске** (`Ctrl+K` в placeholder поиска).
- **Минималистичная работа со спойлерами/исчезающими медиа** (чёткая капсула «Нажмите для просмотра»).

### Что НЕ берём из FinchGram
- Перегруженный трёхколоночный IDE-хром с верхней строкой вкладок и нижней статус-строкой — для `telegram-adwaita` приоритетом остаётся воздушный, чистый стиль Telegram macOS + GNOME HIG.
