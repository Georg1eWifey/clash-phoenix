<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="fa/preview_light.png">
  <img src="fa/preview_dark.png" alt="Clash Phoenix">
</picture>

Clash Phoenix یک کلاینت دسکتاپ بومی برای Mihomo است که با Rust و GPUI نوشته شده. این یک پروژهٔ مستقل است، اما همچنان همان فرمت‌های کانفیگ و پروفایل Clash Verge را می‌خواند تا بتوانید پروفایل‌هایتان را منتقل کنید.

در نسخهٔ v2.6.1 روی یک سیستم Windows 11 (با RTX 4070 SUPER) در مقایسه با بیلد Tauri از Clash Verge Rev اندازه گرفتم: صفحهٔ Home در 220 ms در برابر 577 ms آمادهٔ استفاده می‌شود و حدود 81 MiB در برابر 263 MiB رم مصرف می‌کند. یک لیست با 100k قانون هم در 345 ms در برابر 1,015 ms نمایش داده می‌شود. البته این فقط روی یک سیستم بوده؛ روش تست در [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md) آمده است.

## تم‌ها و لینک‌های گره

![شش صفحهٔ Home در Clash Phoenix کنار هم با تم‌های مختلف](fa/themes.webp)

انتخاب‌گر تم شامل 22 تم آماده با جستجو و کنترل با صفحه‌کلید است، به‌علاوهٔ تم‌های سفارشی که از ده رنگ ساخته می‌شوند. نشان، آیکون سینی سیستم، نمودارها و ویرایشگرهای کد هم از تم پیروی می‌کنند.

![پنجرهٔ افزودن گره‌ها در حال ساخت یک پروفایل جدید از لینک‌های پیست‌شده با قوانین کپی‌شده از پروفایل دیگر](fa/add_nodes.png)

می‌توانید لینک‌های اشتراک‌گذاری (`ss`، `ssr`، `vmess`، `vless`، `trojan`، `anytls`، `hysteria`، `hysteria2`، `tuic`، `wireguard`، `http`، `socks`) یا یک لیست Base64 را در یک پروفایل موجود یا جدید پیست کنید. لینک‌های سابسکریپشن وب همچنان به‌عنوان اشتراک ایمپورت می‌شوند. یک پروفایل جدید می‌تواند قوانین، ارائه‌دهندگان قوانین و گروه‌های پروکسی یک پروفایل دیگر را کپی کند و گروه‌های کپی‌شده از گره‌های پروفایل جدید استفاده می‌کنند. گره‌های اضافه‌شده پس از به‌روزرسانی اشتراک هم باقی می‌مانند، در بخش «ویرایش پروکسی‌ها» نمایش داده می‌شوند و فایل‌های YAML محلی را، از جمله کامنت‌ها، دست‌نخورده نگه می‌دارند.

## مسدودسازی تبلیغات

![پنجرهٔ مسدودسازی تبلیغات با AdGuard DNS filter و EasyList افزوده‌شده به یک اشتراک](fa/ad_blocking.png)

از منوی ⋮ روی کارت هر اشتراک، «مسدودسازی تبلیغات» را باز کنید و برای همان اشتراک فهرست‌های مسدودسازی انتخاب کنید. 12 فهرست آماده وجود دارد، از جمله EasyList، EasyPrivacy، OISD، HaGeZi و AdGuard، و می‌توانید نشانی هر فیلتر Adblock، فایل hosts یا فهرست دامنهٔ دیگری را هم پیست کنید. Phoenix آن‌ها را به مجموعه‌قوانین Mihomo تبدیل می‌کند، هر روز به‌روزشان می‌کند و دامنه‌های منطبق را پیش از قوانین خود اشتراک رد می‌کند. «سایت‌های مجاز» همیشه در دسترس می‌مانند و با یک کلید می‌توان مسدودسازی را موقتاً متوقف کرد.

این قابلیت در حالت قانون کار می‌کند و فقط دامنه‌ها را می‌بیند. تبلیغاتی که از همان نشانی محتوا می‌آیند، مانند YouTube، باقی می‌مانند و ممکن است وب‌سایت خودِ یک شرکت ردیابی هم همراه با ردیاب‌هایش مسدود شود. «برنامه‌های بدون پراکسی» فیلتر نمی‌شوند.

## نصب

نسخهٔ مورد نظرتان را از [Releases](https://github.com/luminebitten/clash-phoenix/releases) دانلود کنید:

- ویندوز: `setup.exe` (x64، arm64). امضای کد ندارد، پس ممکن است SmartScreen هشدار بدهد.
- نسخهٔ macOS: <code dir="ltr">.dmg</code> (Intel، Apple Silicon). تأیید (notarize) نشده، پس در اولین اجرا Gatekeeper گیر می‌دهد.
- لینوکس: <code dir="ltr">.deb</code> و <code dir="ltr">.rpm</code> (x64، arm64، armv7). نسخهٔ armv7 فقط روی Wayland اجرا می‌شود.

برنامه روزی یک بار دنبال آپدیت می‌گردد، در پس‌زمینه دانلودش می‌کند و وقتی آمادهٔ نصب شد دکمه‌ای در نوار کناری نشان می‌دهد. اگر نخواستید می‌توانید از بخش تنظیمات خاموشش کنید. نسخهٔ لینوکس داخل ماشین مجازی زیر Sway روی Wayland بومی تست شده است؛ Hyprland و macOS هنوز به‌صورت دستی تست نشده‌اند.

قبل از روشن کردن پراکسی سیستم یا TUN، هر مدیر پراکسی دیگری را ببندید؛ وگرنه سر پورت‌ها، DNS، رابط TUN و سرویس با هم تداخل پیدا می‌کنند. برنامهٔ Phoenix پوشهٔ کانفیگ جداگانهٔ خودش را دارد (`io.github.georg1ewifey.clash-phoenix`) و کاری به کانفیگ Verge شما ندارد. در اولین اجرا پیشنهاد می‌دهد اشتراک‌ها و تنظیمات Clash Verge شما را کپی کند. این کار را بعداً هم از مسیر تنظیمات ← تنظیمات پیشرفته Phoenix می‌توانید انجام دهید.

## میان‌برها

| ویندوز / لینوکس | macOS | عملکرد |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | رفتن به یک صفحه یا تنظیم |
| `Ctrl+F` | `⌘F` | فوکوس روی جستجو در صفحهٔ فعلی |
| `Ctrl+1` تا `Ctrl+8` | `⌘1` تا `⌘8` | جابه‌جایی بین صفحه‌ها به ترتیب نوار کناری |
| <code dir="ltr">Ctrl+,</code> | <code dir="ltr">⌘,</code> | باز کردن تنظیمات |
| `Ctrl+B` | `⌘B` | باز و بسته کردن نوار کناری |
| `Ctrl+W` | `⌘W` | پنهان کردن پنجره در سینی سیستم |

دکمه‌های کناری ماوس بین صفحه‌ها عقب و جلو می‌روند. برای اسکرول، دکمهٔ میانی ماوس را نگه دارید و حرکت دهید، یا یک بار کلیک کنید تا اسکرول تا کلیک بعدی ادامه داشته باشد. اسکرول با دکمهٔ میانی در لینوکس خاموش است، چون آنجا متن پیست می‌کند.

کلیک روی نشان به‌طور پیش‌فرض جستجو را باز می‌کند. از مسیر تنظیمات ← کلیک روی نشان می‌توانید آن را به انتخاب‌گر تم، Home، تنظیمات، جابه‌جایی پنجره در ویندوز یا هیچ‌کدام در سیستم‌های دیگر تغییر دهید.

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

شروع‌شده از [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) در کامیت [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). از [Mihomo](https://github.com/MetaCubeX/mihomo)، [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc)، [GPUI](https://github.com/zed-industries/gpui)، [GPUI Component](https://github.com/longbridge/gpui-component) و [Maple Mono](https://github.com/subframe7536/maple-font) استفاده می‌کند. تم‌های داخلی از پالت رنگ [Rosé Pine](https://rosepinetheme.com/en/palette/) و چند پالت دیگر استفاده می‌کنند. همهٔ منابع، همراه با متن کامل مجوزها و قدردانی‌ها، در [docs/NOTICE.md](NOTICE.md) آمده‌اند.

[حریم خصوصی](../PRIVACY.md) · [مشارکت](../CONTRIBUTING.md) · [تغییرات](../Changelog.md) · [GPL-3.0](../LICENSE)
