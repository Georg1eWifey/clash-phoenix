<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ja.md">日本語</a> · <a href="README_ko.md">한국어</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

Fiz um fork do [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) e troquei a interface em Tauri/React por Rust nativo com GPUI. Por baixo dos panos ele continua rodando Mihomo e mantém os mesmos formatos de configuração e de perfis.

Medido em uma máquina com Windows 11 (RTX 4070 SUPER) contra o build original em Tauri: a tela Início fica utilizável em 220 ms contra 577 ms e usa por volta de 81 MiB contra 263 MiB de memória. Uma lista com 100k regras aparece em 345 ms contra 1,015 ms. Isso é só em uma máquina; o método está em [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md).

## Instalação

Baixe um build em [Releases](https://github.com/Georg1eWifey/clash-phoenix/releases):

- Windows: `setup.exe` (x64, arm64). Não tem assinatura de código, então o SmartScreen pode avisar.
- macOS: `.dmg` (Intel, Apple Silicon). Não é notarizado, então o Gatekeeper vai reclamar na primeira vez que abrir.
- Linux: `.deb` e `.rpm` (x64, arm64, armv7). O build armv7 só roda em Wayland.

O app verifica atualizações uma vez por dia, baixa em segundo plano e mostra um botão na barra lateral quando tiver uma pronta para instalar. Dá para desligar isso em Ajustes. O Linux foi testado em uma VM com Sway em Wayland nativo. O Hyprland e o macOS não foram testados na mão.

Feche qualquer outro gerenciador de proxy antes de ativar o proxy do sistema ou o TUN, senão eles vão brigar por portas, DNS, TUN e pelo serviço. O Phoenix usa o próprio diretório de configuração (`io.github.georg1ewifey.clash-phoenix`) e não mexe na sua config do Verge, então importe seus perfis se estiver migrando.

## Atalhos

| Windows / Linux | macOS | Ação |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Ir para uma página ou configuração |
| `Ctrl+F` | `⌘F` | Focar a busca na página atual |
| `Ctrl+1` a `Ctrl+8` | `⌘1` a `⌘8` | Trocar de página pela ordem da barra lateral |
| `Ctrl+,` | `⌘,` | Abrir Ajustes |
| `Ctrl+B` | `⌘B` | Mostrar ou esconder a barra lateral |
| `Ctrl+W` | `⌘W` | Esconder janela na bandeja |

## Compilar

Instale o Rust via rustup (versão fixada em [rust-toolchain.toml](../rust-toolchain.toml)) e os pré-requisitos nativos listados em [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` baixa o Mihomo e os arquivos de runtime empacotados (auxiliares do serviço, bancos geo); mantenha tudo ao lado do binário. `package` gera um arquivo portátil (ou um bundle `.app` no macOS) em `target/release/dist`. Passe `--installer` se também quiser os instaladores de cada plataforma.

Dar push em uma tag de versão faz o GitHub Actions compilar e publicar todos os alvos; veja [Publicação](../CONTRIBUTING.md#releasing).

## Créditos

Fork do [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) no commit [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). Usa [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component), [Rosé Pine](https://rosepinetheme.com/en/palette/) e [Maple Mono](https://github.com/subframe7536/maple-font). Licenças e atribuições completas estão em [docs/NOTICE.md](NOTICE.md).

[Privacidade](../PRIVACY.md) · [Contribuir](../CONTRIBUTING.md) · [Changelog](../Changelog.md) · [GPL-3.0](../LICENSE)
