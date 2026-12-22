<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ja.md">日本語</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev)를 포크해서 Tauri/React UI를 네이티브 Rust와 GPUI로 바꿨어요. 내부에서는 여전히 Mihomo가 돌아가고, 기존 설정과 프로필 형식도 그대로 유지돼요.

Windows 11 PC 한 대(RTX 4070 SUPER)에서 기존 Tauri 빌드와 비교해 보니, 홈 화면을 쓸 수 있게 되기까지 220 ms vs 577 ms, 메모리 사용량은 대략 81 MiB vs 263 MiB였어요. 10만 개 규칙 목록이 화면에 뜨는 시간은 345 ms vs 1,015 ms예요. PC 한 대에서 잰 결과일 뿐이고, 측정 방법은 [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md)에 적어 뒀어요.

## 설치

[Releases](https://github.com/Georg1eWifey/clash-phoenix/releases)에서 빌드를 내려받으세요:

- Windows: `setup.exe` (x64, arm64). 코드 서명이 안 되어 있어서 SmartScreen 경고가 뜰 수 있어요.
- macOS: `.dmg` (Intel, Apple Silicon). 공증이 안 되어 있어서 처음 실행할 때 Gatekeeper가 막을 거예요.
- Linux: `.deb`와 `.rpm` (x64, arm64, armv7). armv7 빌드는 Wayland에서만 동작해요.

앱은 하루에 한 번 업데이트를 확인해 백그라운드에서 내려받고, 설치할 준비가 되면 사이드바에 버튼을 띄워요. 원치 않으면 설정에서 끌 수 있어요. Linux는 VM의 네이티브 Wayland 위 Sway 환경에서 테스트했어요. Hyprland와 macOS는 아직 직접 테스트하지 않았어요.

시스템 프록시나 TUN을 켜기 전에 다른 프록시 클라이언트는 모두 종료하세요. 안 그러면 포트, DNS, TUN, 서비스를 두고 서로 충돌해요. Phoenix는 자체 설정 디렉터리(`io.github.georg1ewifey.clash-phoenix`)를 쓰고 기존 Verge 설정은 건드리지 않으니, 넘어오실 거면 프로필을 가져오면 돼요.

## 단축키

| Windows / Linux | macOS | 동작 |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | 페이지나 설정으로 이동 |
| `Ctrl+F` | `⌘F` | 현재 페이지 검색창에 포커스 |
| `Ctrl+1` ~ `Ctrl+8` | `⌘1` ~ `⌘8` | 사이드바 순서대로 페이지 전환 |
| `Ctrl+,` | `⌘,` | 설정 열기 |
| `Ctrl+B` | `⌘B` | 사이드바 접기/펼치기 |
| `Ctrl+W` | `⌘W` | 창을 트레이로 숨기기 |

## 빌드

rustup으로 Rust를 설치하고(버전은 [rust-toolchain.toml](../rust-toolchain.toml)에 고정돼 있어요), [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup)에 적힌 네이티브 사전 요구 사항도 함께 설치하세요.

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare`는 Mihomo와 번들 런타임 파일(서비스 도우미, geo 데이터베이스)을 내려받으니 바이너리 옆에 같이 두세요. `package`는 `target/release/dist`에 포터블 아카이브(macOS에서는 `.app` 번들)를 만들어요. 플랫폼별 설치 프로그램도 필요하면 `--installer`를 붙이세요.

버전 태그를 푸시하면 GitHub Actions가 모든 타깃을 빌드해서 배포해요. 자세한 내용은 [릴리스](../CONTRIBUTING.md#releasing)를 참고하세요.

## 크레딧

[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev)의 [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c)에서 포크했어요. [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component), [Rosé Pine](https://rosepinetheme.com/en/palette/), [Maple Mono](https://github.com/subframe7536/maple-font)를 사용해요. 전체 라이선스와 출처는 [docs/NOTICE.md](NOTICE.md)에 있어요.

[개인정보 처리방침](../PRIVACY.md) · [기여하기](../CONTRIBUTING.md) · [변경 이력](../Changelog.md) · [GPL-3.0](../LICENSE)
