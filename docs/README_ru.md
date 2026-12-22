<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ja.md">日本語</a> · <a href="README_ko.md">한국어</a> ·
  <a href="README_pt.md">Português</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

Я форкнул [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) и переписал интерфейс с Tauri/React на нативный Rust и GPUI. Под капотом всё так же работает Mihomo, форматы конфигов и профилей остались прежними.

Замеры на одном ПК с Windows 11 (RTX 4070 SUPER) в сравнении с оригинальной сборкой на Tauri: Главная готова к работе за 220 ms против 577 ms и ест около 81 MiB памяти против 263 MiB. Список из 100k правил отрисовывается за 345 ms против 1,015 ms. Это замеры только на одной машине; методика описана в [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md).

## Установка

Скачайте сборку со страницы [Releases](https://github.com/Georg1eWifey/clash-phoenix/releases):

- Windows: `setup.exe` (x64, arm64). Бинарник не подписан, поэтому SmartScreen может ругаться.
- macOS: `.dmg` (Intel, Apple Silicon). Не прошёл нотаризацию, так что при первом запуске предупредит Gatekeeper.
- Linux: `.deb` и `.rpm` (x64, arm64, armv7). Сборка под armv7 работает только на Wayland.

Приложение раз в сутки проверяет обновления, скачивает их в фоне и показывает кнопку в боковой панели, когда всё готово к установке. Отключить это можно в Настройках. Linux проверялся в виртуалке под Sway на нативном Wayland. Hyprland и macOS вручную не тестировались.

Перед включением системного прокси или TUN закройте любые другие прокси-клиенты, иначе они начнут делить порты, DNS, TUN и службу. Phoenix хранит конфиг в собственной папке (`io.github.georg1ewifey.clash-phoenix`) и не трогает настройки Verge — при переходе просто импортируйте свои профили.

## Горячие клавиши

| Windows / Linux | macOS | Действие |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Перейти к странице или настройке |
| `Ctrl+F` | `⌘F` | Перейти к поиску на текущей странице |
| `Ctrl+1` — `Ctrl+8` | `⌘1` — `⌘8` | Переключить страницу по порядку в боковой панели |
| `Ctrl+,` | `⌘,` | Открыть Настройки |
| `Ctrl+B` | `⌘B` | Показать или скрыть боковую панель |
| `Ctrl+W` | `⌘W` | Свернуть окно в трей |

## Сборка

Установите Rust через rustup (версия зафиксирована в [rust-toolchain.toml](../rust-toolchain.toml)) и нативные зависимости из [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` скачивает Mihomo и нужные для работы файлы (утилиты службы, гео-базы) — держите их рядом с бинарником. `package` собирает портативный архив (или бандл `.app` на macOS) в `target/release/dist`. Если нужны ещё и установщики под платформу, передайте `--installer`.

Пуш тега с версией запускает GitHub Actions, который собирает и публикует все платформы; подробности в [Выпуск релизов](../CONTRIBUTING.md#releasing).

## Благодарности

Форк [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) от коммита [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). Используются [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component), [Rosé Pine](https://rosepinetheme.com/en/palette/) и [Maple Mono](https://github.com/subframe7536/maple-font). Полные лицензии и список авторов — в [docs/NOTICE.md](NOTICE.md).

[Конфиденциальность](../PRIVACY.md) · [Участие в разработке](../CONTRIBUTING.md) · [Изменения](../Changelog.md) · [GPL-3.0](../LICENSE)
