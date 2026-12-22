<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

من [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) را فورک کردم و رابط کاربری Tauri/React آن را با Rust بومی و GPUI عوض کردم. زیر کار همچنان Mihomo اجرا می‌شود و همان فرمت‌های کانفیگ و پروفایل قبلی را نگه داشته است.

روی یک سیستم Windows 11 (با RTX 4070 SUPER) در مقایسه با نسخهٔ اصلی Tauri اندازه گرفتم: صفحهٔ Home در 220 ms در برابر 577 ms آمادهٔ استفاده می‌شود و حدود 81 MiB در برابر 263 MiB رم مصرف می‌کند. یک لیست با 100k قانون هم در 345 ms در برابر 1,015 ms نمایش داده می‌شود. البته این فقط روی یک سیستم بوده؛ روش تست در [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md) آمده است.

## نصب

نسخهٔ مورد نظرتان را از [Releases](https://github.com/Georg1eWifey/clash-phoenix/releases) دانلود کنید:

- ویندوز: `setup.exe` (x64، arm64). امضای کد ندارد، پس ممکن است SmartScreen هشدار بدهد.
- نسخهٔ macOS: <code dir="ltr">.dmg</code> (Intel، Apple Silicon). تأیید (notarize) نشده، پس در اولین اجرا Gatekeeper گیر می‌دهد.
- لینوکس: <code dir="ltr">.deb</code> و <code dir="ltr">.rpm</code> (x64، arm64، armv7). نسخهٔ armv7 فقط روی Wayland اجرا می‌شود.

برنامه روزی یک بار دنبال آپدیت می‌گردد، در پس‌زمینه دانلودش می‌کند و وقتی آمادهٔ نصب شد دکمه‌ای در نوار کناری نشان می‌دهد. اگر نخواستید می‌توانید از بخش تنظیمات خاموشش کنید. نسخهٔ لینوکس داخل ماشین مجازی زیر Sway روی Wayland بومی تست شده است؛ Hyprland و macOS هنوز به‌صورت دستی تست نشده‌اند.

قبل از روشن کردن پراکسی سیستم یا TUN، هر مدیر پراکسی دیگری را ببندید؛ وگرنه سر پورت‌ها، DNS، رابط TUN و سرویس با هم تداخل پیدا می‌کنند. برنامهٔ Phoenix پوشهٔ کانفیگ جداگانهٔ خودش را دارد (`io.github.georg1ewifey.clash-phoenix`) و کاری به کانفیگ Verge شما ندارد؛ پس اگر دارید مهاجرت می‌کنید، پروفایل‌هایتان را ایمپورت کنید.

## میان‌برها

| ویندوز / لینوکس | macOS | عملکرد |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | رفتن به یک صفحه یا تنظیم |
| `Ctrl+F` | `⌘F` | فوکوس روی جستجو در صفحهٔ فعلی |
| `Ctrl+1` تا `Ctrl+8` | `⌘1` تا `⌘8` | جابه‌جایی بین صفحه‌ها به ترتیب نوار کناری |
| <code dir="ltr">Ctrl+,</code> | <code dir="ltr">⌘,</code> | باز کردن تنظیمات |
| `Ctrl+B` | `⌘B` | باز و بسته کردن نوار کناری |
| `Ctrl+W` | `⌘W` | پنهان کردن پنجره در سینی سیستم |

## بیلد از سورس

اول Rust را با rustup نصب کنید (نسخه در [rust-toolchain.toml](../rust-toolchain.toml) ثابت شده) و پیش‌نیازهای بومی فهرست‌شده در [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup) را هم نصب کنید.

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

دستور `prepare` هستهٔ Mihomo و فایل‌های اجرایی همراهش (ابزارهای سرویس و دیتابیس‌های geo) را دانلود می‌کند؛ آن‌ها را کنار فایل اجرایی نگه دارید. دستور `package` یک آرشیو پرتابل (یا بستهٔ <code dir="ltr">.app</code> در macOS) در `target/release/dist` می‌سازد. اگر نصب‌کنندهٔ مخصوص هر پلتفرم را هم می‌خواهید، <code dir="ltr">--installer</code> را به دستور بدهید.

با پوش کردن یک تگ نسخه، GitHub Actions همهٔ پلتفرم‌ها را بیلد و منتشر می‌کند؛ جزئیاتش در [انتشار نسخه](../CONTRIBUTING.md#releasing) هست.

## منابع و قدردانی

فورک‌شده از [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) در کامیت [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). از [Mihomo](https://github.com/MetaCubeX/mihomo)، [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc)، [GPUI](https://github.com/zed-industries/gpui)، [GPUI Component](https://github.com/longbridge/gpui-component)، [Rosé Pine](https://rosepinetheme.com/en/palette/) و [Maple Mono](https://github.com/subframe7536/maple-font) استفاده می‌کند. متن کامل مجوزها و قدردانی‌ها در [docs/NOTICE.md](NOTICE.md) آمده است.

[حریم خصوصی](../PRIVACY.md) · [مشارکت](../CONTRIBUTING.md) · [تغییرات](../Changelog.md) · [GPL-3.0](../LICENSE)
