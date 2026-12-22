<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">Rust와 GPUI로 만든 네이티브 Mihomo 데스크톱 클라이언트</p>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ja.md">日本語</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="프로필 및 네트워크 제어, 라우팅 모드, 실시간 업로드 및 다운로드 차트가 표시된 Clash Phoenix 홈 화면">
</picture>

Phoenix는 [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev)의 독립 포크입니다.
데스크톱 인터페이스는 Rust로 작성되었으며, 여덟 개의 페이지가 하나의 네이티브 창,
키보드 검색기, 실행 중인 Mihomo 코어의 실시간 뷰를 공유합니다.

## 시작하기

1. [이 저장소의 릴리스](https://github.com/Georg1eWifey/clash-phoenix/releases)에서 빌드를 설치하거나
   [소스에서 빌드](#소스에서-빌드)하세요. 압축 파일을 사용하는 경우 실행 전에 디렉터리 전체를 압축 해제하세요.
2. **프로필**에서 구독 URL을 붙여 넣고 **가져오기**를 선택하거나, **새로 만들기 → 로컬**로 YAML 파일을 엽니다.
   사용할 프로필을 선택하세요.
3. **프록시**를 열어 노드를 선택하고 지연 시간을 확인합니다. **규칙** 모드는 프로필의 라우팅 규칙을 따릅니다.
4. **홈**에서 운영체제의 프록시 설정을 따르는 앱을 위해 **시스템 프록시**를 활성화할 수 있습니다.
   **TUN**은 추가 권한이 필요하며 서비스가 필요할 수 있습니다.

Phoenix는 별도의 설정 디렉터리를 사용합니다. 마이그레이션할 때는 기존 파일의 사본을 보관하고
사용 중인 프로필을 가져오세요. 시스템 전역 라우팅을 활성화하기 전에 다른 프록시 관리자는 종료해야 합니다.
두 클라이언트가 같은 포트, 시스템 프록시, DNS, TUN 장치 또는 권한 있는 서비스를 두고 충돌할 수 있습니다.

## 둘러보기

- **홈**은 실시간 트래픽, 코어 메모리, 연결 수, 네트워크 상태를 보여 줍니다. 그래프 위에 마우스를 올리면
  타임스탬프와 정확한 속도를 확인할 수 있습니다. 1분, 5분, 10분 간격으로 전환하거나 부드럽게 표시를 켜고 끌 수 있습니다.
- **프록시**는 노드를 그룹화하고 프로필별 선택을 기억하며, 지연 시간 테스트, 정렬, 체인을 지원합니다.
- **프로필**은 구독, YAML, JavaScript 확장, 프로필별 규칙을 관리합니다.
- **연결**에서는 세션을 확인하고 종료하며, 열을 배치하고 빠른 규칙을 만들 수 있습니다.
- **규칙**은 활성 규칙 집합을 검색하고 프로바이더 목록을 표시합니다. **로그**는 실시간 메시지를 일시 중지하고 필터링할 수 있습니다.
- **테스트**는 현재 경로를 통한 연결 가능 여부를 확인합니다. **설정**에는 포트, DNS,
  컨트롤러, 백업, 단축키, 시작 프로그램, 모양 설정이 포함됩니다.

| Windows 및 Linux | macOS | 동작 |
| --- | --- | --- |
| Ctrl+K | ⌘K | 페이지 또는 설정 찾기 |
| Ctrl+F | ⌘F | 사용 가능한 경우 검색창에 포커스 |
| Ctrl+1 ~ Ctrl+8 | ⌘1 ~ ⌘8 | 사이드바 순서대로 페이지 열기 |
| Ctrl+, | ⌘, | 설정 열기 |
| Ctrl+B | ⌘B | 사이드바 접기/펼치기 |
| Ctrl+R | ⌘R | 현재 화면 새로 고침 |
| Ctrl+W | ⌘W | 대시보드 닫기 |

**설정 → 테마 모드**에서 시스템 설정을 따르거나 Rosé Pine, Moon, Dawn을 선택할 수 있습니다.
Phoenix 로고는 팔레트와 사용자 지정 강조 색상을 따르며, Maple Mono NF 폰트가 기본 포함되어 있습니다.
설정 검색에서 **그래픽**을 검색하면 렌더러와 장치를 확인할 수 있습니다. GPUI는 Windows에서 Direct3D 11,
Linux에서 Vulkan과 OpenGL을 지원하는 wgpu, macOS에서 Metal을 사용합니다.

## 소스에서 빌드

rustup으로 Rust를 설치하고 [플랫폼별 네이티브 사전 요구 사항](../CONTRIBUTING.md#development-setup)을 준비하세요.
Cargo는 [rust-toolchain.toml](../rust-toolchain.toml)에 고정된 버전을 사용합니다.

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

마지막 명령의 결과물은 `target/release/dist`에 저장됩니다. 플랫폼별 설치 프로그램은 `cargo xtask package --installer`로
생성할 수 있습니다. 준비 단계에서는 코어, 서비스 도우미, 지리적 데이터베이스를 다운로드합니다.
이 파일들은 앱과 함께 보관하세요. 데스크톱 빌드는 전 과정에서 Cargo를 사용합니다.

## 이 포크에 대하여

업스트림 분기 지점은 [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c)입니다.
Phoenix는 호환되는 설정 및 프로필 형식과 별도로 배포되는
[Mihomo](https://github.com/MetaCubeX/mihomo) 코어 및 [서비스](https://github.com/clash-verge-rev/clash-verge-service-ipc)를 유지합니다.
[GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component),
[Rosé Pine](https://rosepinetheme.com/en/palette/), [Maple Mono](https://github.com/subframe7536/maple-font),
Material 아이콘을 사용합니다. 자세한 내용은 [라이선스 및 크레딧](NOTICE.md)을 참고하세요.

[개인정보 처리](../PRIVACY.md) · [성능 측정](../scripts/perf/GUIDE.md) ·
[기여 안내](../CONTRIBUTING.md) · [변경 사항](../Changelog.md) · [GPL-3.0](../LICENSE)
