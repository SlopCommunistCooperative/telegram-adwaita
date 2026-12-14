# План миграции форка (`paper-plane` → `telegram-adwaita`) — ✅ M0 завершён

Документ фиксирует выполненные технические шаги по переводу унаследованной кодовой базы `paper-plane 0.1.0-beta.5` (июнь 2024) на актуальный стек Fedora 45 (декабрь 2026).

---

## 1. Исходное состояние vs итоговый стек (M0)

| Компонент | Было в `paper-plane` | Стало в `telegram-adwaita` (M0) | Статус на Fedora 45 |
|---|---|---|---|
| Rust | edition 2021 | edition 2021 (`rustc 1.97.1`) | ✅ Работает |
| `gtk4` (crate / system) | `0.8` (`gnome_45`) / `>= 4.12` | `0.11` (`gnome_47`, `blueprint`) / `4.24.2` | ✅ Работает |
| `libadwaita` (crate / system) | `0.6` (`v1_5`) / `>= 1.4` | `0.9` (`v1_8`) / `1.10.0` | ✅ Работает |
| TDLib wrapper | `tdlib = "0.10"` | `tdlib = { package = "tdlib-rs", version = "1.4", features = ["download-tdlib"] }` | ✅ Работает (требуется патч в M1 для `Gift.background`) |
| TDLib C++ library | `tdjson == 1.8.19` (system) | `TDLib 1.8.61` (Layer 222, через `download-tdlib`) | ✅ Работает (`$ORIGIN` RUNPATH + копия в `_build/src/`) |
| `origami` (git) | `v0.8.1` (`LoadingIndicator`) | **Удалён** → нативный `Adw.Spinner` | ✅ Готово |
| `gtk-rlottie-rs` (git) | `v0.8.1` (`gtk4 0.8`) | Временно убран (заглушка для TGS; возврат в M3) | ✅ Собирается без `rlottie-devel` |
| `libshumate` | `0.5` | Временно убран (фолбэк-карта с координатами и OSM; опционально вернуть позже) | ✅ Собирается без `libshumate-devel` |
| `GtkListView.reversed` | Неофициальный патч GTK4 (`gtk-reversed-list.patch`) | **Удалён** → адаптер `ReversedListModel` в `chat_history.rs` | ✅ Работает на стоковом GTK 4.24 |
| `blueprint-compiler` | Wrap `v0.6.0` | Wrap обновлён до `v0.18.0` (Python 3.15 + GI) | ✅ Компилирует все `.blp` |

---

## 2. Системные зависимости на Fedora 45

### Обязательные для запуска M0
Предсобранная `libtdjson.so.1.8.61` из `tdlib-rs` (`download-tdlib`) слинкована с LLVM `libc++`, поэтому на Fedora 45 нужны 3 runtime-пакета:
```bash
sudo dnf install libcxx libcxxabi llvm-libunwind
```

### Понадобятся на следующих этапах (M3–M6)
```bash
# M3 (TGS/WebM стикеры, видео, голосовые) + M4 (Mini Apps) + опционально карты:
sudo dnf install rlottie-devel gstreamer1-devel gstreamer1-plugins-base-devel webkitgtk6.0-devel libshumate-devel
```

---

## 3. Чек-лист миграции M0 (выполнено)

### Шаг 1. Ребрендинг и конфиг сборки
- [x] `meson.build`: имя проекта `telegram-adwaita`, `base_id = 'io.github.mrcook1e.TelegramAdwaita'`, удалены `dependency('tdjson')` и `dependency('shumate-1.0')`, подняты `gtk4 >= 4.16`, `libadwaita-1 >= 1.6`.
- [x] `Cargo.toml`: `name = "telegram-adwaita"`, версия `0.1.0`, убраны `ori`, `rlt`, `shumate`.
- [x] `data/` и `po/POTFILES.in`: переименованы `.desktop.in.in`, `.gschema.xml.in` (путь `/io/github/mrcook1e/telegram-adwaita/`), `.metainfo.xml.in.in`, SVG-иконки; каталог данных `~/.local/share/telegram-adwaita`.
- [x] `data/meson.build` и `src/main.rs`: автокомпиляция `gschemas.compiled`, автопоиск `.gresource` и схем при запуске из `_build/`, поддержка `TELEGRAM_API_ID` / `TELEGRAM_API_HASH`.

### Шаг 2. Переезд на `tdlib-rs 1.4` (`TDLib 1.8.61`, Layer 222)
- [x] Подключён алиас `tdlib = { package = "tdlib-rs", version = "1.4", features = ["download-tdlib"] }`.
- [x] Обновлены сигнатуры `tdlib::functions::*`, поля структур (`MessageOrigin`, `ChatFolderInfo`, `SponsoredMessage`, `get_message_properties`, `ChatMemberStatus`, `UserStatus`, `ThemeSettings`, `InputMessage*` и др.).
- [x] Настроен `build.rs` (`-Wl,-rpath,$ORIGIN`) и копирование `libtdjson.so*` рядом с `_build/src/telegram-adwaita`.

### Шаг 3. Поднятие `gtk4 0.11` + `libadwaita 0.9`
- [x] Заменён `$OriLoadingIndicator` → `Adw.Spinner`, `adw::AboutWindow` → `adw::AboutDialog`.
- [x] Обновлён синтаксис `glib::clone!` (`@weak` → `#[weak]`) и `@implements` в `glib::wrapper!` по всему проекту.
- [x] Заменены `shumate` (фолбэк-виджет карты) и `gtk-rlottie` (безопасная заглушка TGS).
- [x] Удалено нестандартное свойство `GtkListView.reversed` (из `build-aux/gtk-reversed-list.patch`) и внедрён `ReversedListModel` для работы на системном GTK 4.24.

### Шаг 4. Сборка и живой smoke-тест
- [x] `meson setup _build -Dprofile=development && meson compile -C _build` проходит с 0 ошибок.
- [x] `meson test -C _build validate-desktop validate-gschema` — 2/2 OK.
- [x] Приложение запущено на Fedora 45 (Wayland), успешно авторизовалось в живом аккаунте Telegram и открыло чаты.

---

## 4. Обнаруженные в ходе теста проблемы (перенесены в M1)

По результатам живого прогона выявлены и задокументированы в [docs/PERFORMANCE_OPTIMIZATION.md](PERFORMANCE_OPTIMIZATION.md):
1. Паника `attempt to subtract with overflow` в `src/ui/session/sidebar/selection.rs:234` при выборе пустой папки.
2. Паника `Error("missing field \`background\`")` в `tdlib-rs 1.4.0` при десериализации подарков (`Gift.background` не помечен `Option`/`#[serde(default)]`).
3. Просадка плавности прокрутки до ~40 FPS вместо 90–120 FPS (debug-сборка `opt-level=0`, синхронное декодирование аватаров без кэша, `gsk::GLShader` под Vulkan, пересоздание виджетов в `MessageRow`/`MessageBubble`, спам `view_messages` и `get_message_properties`).

---

## 5. Как получить свои `TELEGRAM_API_ID` и `TELEGRAM_API_HASH`

1. Открыть [my.telegram.org](https://my.telegram.org) → **API development tools**.
2. Создать приложение (Platform: `Desktop`).
3. Передавать при запуске через переменные окружения (никогда не коммитить ключи в git):
   ```bash
   TELEGRAM_API_ID=... TELEGRAM_API_HASH=... ./_build/src/telegram-adwaita
   ```
