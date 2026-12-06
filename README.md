# ReaderForMiBand (QuickNote) — AstroBox ↔ Xiaomi VelaOS

Минимальное решение из двух частей для отправки произвольного UTF-8 текста (кириллица, латиница, переносы строк, эмодзи) напрямую **с любого устройства** (iPhone / iPad / Android / Windows / macOS / Linux) через приложение **AstroBox v2** на фитнес-браслеты и часы на базе **Xiaomi VelaOS (HyperOS)** по встроенному каналу **Interconnect** — без создания `.txt`-файлов.

---

## Совместимость

- **Отправитель (где работает плагин `.abp`):** любое устройство, на которое установлен **AstroBox v2** — **iOS, iPadOS, Android, Windows, macOS, Linux**.
- **Получатель (где работает Quick App `.rpk`):** любые носимые устройства Xiaomi на базе **Xiaomi VelaOS / HyperOS**, поддерживающие установку сторонних `.rpk` и протокол Interconnect через AstroBox (включая **Xiaomi Smart Band 10** `miwear.watch.o66gl`, Smart Band 9 / 9 Pro / 8 Pro, Redmi Watch 4 / 5, Xiaomi Watch S3 / S4 и др.).
  - Интерфейс оптимизирован под вытянутый капсульный AMOLED-экран **Xiaomi Smart Band 10** (`212×520`, `designWidth: 212`), а благодаря адаптивной вёрстке (`width: 100%`, `flex: 1`) корректно масштабируется и на других экранах VelaOS.

---

## Возможности

### 1. Приложение на часы / браслет — `QuickNote` (`com.custom.quicknote`, `.rpk`)
- Чисто чёрный фон (`#000000`), высококонтрастный читаемый текст (`#f2f2f7`) с переносом по словам и вертикальной прокруткой (`<scroll>`).
- Верхняя панель управления: уменьшение/увеличение шрифта (`A-` / `A+`, сохраняется между запусками), очистка экрана (`CLR`) и выход (`×` + свайп вправо).
- Приём сообщений через `@system.interconnect` со сборкой длинных текстов по чанкам (`{ id, index, total, data }`), поддержкой обычных неразбитых строк и отправкой подтверждения доставки (ACK).
- Локальное хранение последнего текста в энергонезависимой памяти `@system.storage`.

### 2. Плагин для AstroBox v2 — `QuickNote Sender` (`.abp`)
- Нативный **WebAssembly Component** (`wasm32-wasip2`, `api_level: 3`, `wasi_version: 2`, размер `.abp` ~69 КБ).
- Удобный интерфейс на мобильных и десктопных экранах: многострочное поле ввода `<textarea>` (свободная вставка из буфера без сброса клавиатуры на iOS), кнопки **«Отправить на часы»**, **«Очистить»** и **«Проверить подключение»**, индикатор статуса с подсчётом байт UTF-8, числа пакетов и подтверждением доставки `✓`.
- Безопасная нарезка длинных UTF-8 текстов строго по границам Unicode-символов на JSON-фреймы `≤ 512 байт`.
- **Автозапуск приложения на часах:** при нажатии **«Отправить на часы»** плагин сам запускает `QuickNote` на часах через `thirdpartyapp::launch_qa` и при холодном старте автоматически досылает текст по таймеру до получения ACK.

---

## Быстрая установка (v1.0.0)

Готовые собранные файлы находятся в папке [`READY/`](./READY) (и в разделе **Releases**):
- `READY/com.custom.quicknote.rpk` — Quick App для браслета/часов (Xiaomi VelaOS).
- `READY/QuickNote-Sender.abp` — Wasm-плагин для AstroBox v2.

### Шаги установки
1. Скачайте `com.custom.quicknote.rpk` и `QuickNote-Sender.abp` на нужное устройство (телефон или ПК с установленным **AstroBox**).
2. **Установка на часы / браслет:** откройте **AstroBox** (устройство должно быть подключено) → раздел **Приложения (QuickApps)** вашего браслета/часов → **Установить локально** → выберите `com.custom.quicknote.rpk`.
3. **Установка плагина в AstroBox:** перейдите во вкладку **Плагины (Plugins)** → нажмите **`+`** в правом верхнем углу → выберите `QuickNote-Sender.abp` → **полностью перезапустите AstroBox**.
4. Откройте плагин **QuickNote Sender**, подтвердите запрошенные разрешения (`device`, `thirdpartyapp`, `interconnect`, `register_interconnect_recv`), вставьте текст и нажмите **«Отправить на часы»**.

---

## Сколько хранится текст на часах?

Текст сохраняется в энергонезависимой флеш-памяти часов через `@system.storage` (песочница приложения `com.custom.quicknote`):
- **Не пропадает** при выходе из приложения, выключении экрана, отключении Bluetooth и **перезагрузке часов**.
- **Хранится бессрочно**, пока вы сами не:
  1. Отправите новый текст (он перезапишет предыдущий).
  2. Нажмёте **`CLR`** на часах или **«Очистить»** в плагине AstroBox.
  3. Удалите приложение `QuickNote` или сделаете сброс часов до заводских настроек.

> Практический ориентир по объёму одного сохранённого текста в `@system.storage` на VelaOS — обычно до нескольких десятков килобайт (несколько тысяч слов кириллицей).

---

## Структура репозитория

```text
.
├── READY/                                 # Готовые к установке артефакты v1.0.0
│   ├── com.custom.quicknote.rpk           # Собранный и подписанный Quick App (VelaOS)
│   └── QuickNote-Sender.abp               # Собранный Wasm-плагин (AstroBox v2)
├── vela-quicknote/                        # Часть 1: Xiaomi VelaOS Quick App
│   ├── package.json
│   └── src/
│       ├── manifest.json                  # package: com.custom.quicknote, designWidth: 212
│       ├── app.ux
│       ├── common/logo.png
│       └── pages/index/index.ux           # UI, прокрутка, @system.storage, @system.interconnect
├── astrobox-quicknote-plugin/             # Часть 2: AstroBox v2 Rust/Wasm плагин
│   ├── Cargo.toml
│   ├── Cargo.lock
│   ├── rust-toolchain.toml                # Зафиксирован rustc 1.97.1 (WASI 0.2.9)
│   ├── manifest.json                      # api_level: 3, wasi_version: 2
│   ├── icon.png
│   ├── .cargo/config.toml                 # target = "wasm32-wasip2"
│   ├── scripts/build_dist.py              # Сборка .wasm и упаковка .abp
│   ├── wit/                               # Официальные WIT-контракты AstroBox psys-world-v3
│   └── src/lib.rs                         # UI, UTF-8 чанкер, launch_qa, Interconnect, ACK
├── .gitignore
├── LICENSE
└── README.md
```

---

## Протокол обмена (Interconnect / QAIC)

Обе стороны используют один `package`: **`com.custom.quicknote`**.

- **Передача текста (чанки `≤ 512` байт UTF-8):**
  ```json
  { "id": "m1", "index": 0, "total": 3, "data": "Часть текста..." }
  ```
- **Очистка экрана часов с телефона/ПК:**
  ```json
  { "cmd": "clear", "id": "clr-2" }
  ```
- **Подтверждение доставки от часов (ACK):**
  ```json
  { "ack": true, "id": "m1", "status": "ok" }
  ```

---

## Сборка из исходников (Windows)

### Требования
- **Node.js** 18+ (для сборки `.rpk` через `aiot-toolkit`)
- **Python 3** (для скрипта упаковки `.abp`)
- **Rust (`rustup`)** с тулчейном **`1.97.1`** и таргетом `wasm32-wasip2` (автоматически подхватывается из `rust-toolchain.toml`; версии `rustc 1.100+` генерируют `wasi:*@0.2.12`, несовместимый с `wasmtime 38` внутри AstroBox v2 `api_level: 3`)

### 1. Сборка `.rpk` (Xiaomi VelaOS)
```powershell
cd vela-quicknote
npm.cmd install
.\node_modules\.bin\aiot.cmd build
```
Готовый файл появится в `vela-quicknote\dist\com.custom.quicknote.debug.1.0.0.rpk`.
*(Также проект можно открыть и собрать через **Xiaomi AIoT IDE**.)*

### 2. Сборка `.abp` (AstroBox v2 Wasm плагин)
```powershell
rustup toolchain install 1.97.1 --target wasm32-wasip2
cd astrobox-quicknote-plugin
python scripts/build_dist.py --release --package
```
Готовый файл появится в `astrobox-quicknote-plugin\dist\QuickNote Sender.abp`.

---

## Лицензия

[MIT](./LICENSE)
