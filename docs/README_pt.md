<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ja.md">日本語</a> · <a href="README_ko.md">한국어</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="pt/preview_light.png">
  <img src="pt/preview_dark.png" alt="Clash Phoenix">
</picture>

O Clash Phoenix é um cliente desktop nativo para Mihomo escrito em Rust e GPUI. Ele é um projeto próprio e continua lendo os mesmos formatos de configuração e de perfis do Clash Verge, então você pode trazer seus perfis.

Medido na v2.6.1 em uma máquina com Windows 11 (RTX 4070 SUPER) contra o build em Tauri do Clash Verge Rev: a tela Início fica utilizável em 220 ms contra 577 ms e usa por volta de 81 MiB contra 263 MiB de memória. Uma lista com 100k regras aparece em 345 ms contra 1,015 ms. Isso é só em uma máquina; o método está em [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md).

## Temas e links de nós

![Seis telas Início do Clash Phoenix lado a lado em temas diferentes](pt/themes.webp)

O seletor de temas tem 22 predefinições com busca e controle pelo teclado, além de temas personalizados montados com dez cores. O logotipo, o ícone da bandeja, os gráficos e os editores de código acompanham o tema.

![A caixa de diálogo Adicionar nós criando um novo perfil a partir de links colados com regras copiadas de outro perfil](pt/add_nodes.png)

Você pode colar links de compartilhamento (`ss`, `ssr`, `vmess`, `vless`, `trojan`, `anytls`, `hysteria`, `hysteria2`, `tuic`, `wireguard`, `http`, `socks`) ou uma lista em Base64 em um perfil existente ou em um novo. URLs de assinatura web continuam sendo importadas como assinaturas. Um perfil novo pode copiar as regras, os provedores de regras e os grupos de proxy de outro perfil, e os grupos copiados usam os nós do novo perfil. Os nós adicionados sobrevivem às atualizações de assinatura, aparecem em Editar proxies e deixam os arquivos YAML locais intactos, incluindo comentários.

## Bloqueio de anúncios

![A caixa de diálogo Bloqueio de anúncios com AdGuard DNS filter e EasyList adicionadas a uma assinatura](pt/ad_blocking.png)

Escolha listas de bloqueio para cada assinatura em Bloqueio de anúncios, no menu ⋮ do cartão dela. Há 12 opções, incluindo EasyList, EasyPrivacy, OISD, HaGeZi e AdGuard, e você pode colar a URL de qualquer outro filtro Adblock, arquivo hosts ou lista de domínios. O Phoenix as converte em conjuntos de regras do Mihomo, atualiza tudo diariamente e rejeita os domínios correspondentes antes das regras da própria assinatura. Os sites em Sites permitidos sempre passam, e um botão pausa o bloqueio.

Funciona no modo Regra e só enxerga domínios. Anúncios vindos do mesmo endereço que o conteúdo, como no YouTube, permanecem, e o site de uma empresa de rastreamento pode ser bloqueado junto com seus rastreadores. O que está em Aplicativos sem proxy não é filtrado.

## Instalação

Baixe um build em [Releases](https://github.com/luminebitten/clash-phoenix/releases):

- Windows: `setup.exe` (x64, arm64). Não tem assinatura de código, então o SmartScreen pode avisar.
- macOS: `.dmg` (Intel, Apple Silicon). Não é notarizado, então o Gatekeeper vai reclamar na primeira vez que abrir.
- Linux: `.deb` e `.rpm` (x64, arm64, armv7). O build armv7 só roda em Wayland.

O app verifica atualizações uma vez por dia, baixa em segundo plano e mostra um botão na barra lateral quando tiver uma pronta para instalar. Dá para desligar isso em Ajustes. O Linux foi testado em uma VM com Sway em Wayland nativo. O Hyprland e o macOS não foram testados na mão.

Feche qualquer outro gerenciador de proxy antes de ativar o proxy do sistema ou o TUN, senão eles vão brigar por portas, DNS, TUN e pelo serviço. O Phoenix usa o próprio diretório de configuração (`io.github.georg1ewifey.clash-phoenix`) e não mexe na sua config do Verge. Na primeira execução ele oferece copiar suas assinaturas e configurações do Clash Verge. Também dá para fazer isso depois em Configurações > Configurações Avançadas do Phoenix.

## Atalhos

| Windows / Linux | macOS | Ação |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Ir para uma página ou configuração |
| `Ctrl+F` | `⌘F` | Focar a busca na página atual |
| `Ctrl+1` a `Ctrl+8` | `⌘1` a `⌘8` | Trocar de página pela ordem da barra lateral |
| `Ctrl+,` | `⌘,` | Abrir Ajustes |
| `Ctrl+B` | `⌘B` | Mostrar ou esconder a barra lateral |
| `Ctrl+W` | `⌘W` | Esconder janela na bandeja |

Os botões laterais do mouse voltam e avançam entre páginas. Segure o botão do meio e mova para rolar, ou clique uma vez para continuar rolando até o próximo clique. A rolagem com o botão do meio fica desligada no Linux, onde ele cola texto.

Clicar no logotipo abre a busca por padrão. Em Ajustes > Clique no logotipo você pode mudar para o seletor de temas, Início, Ajustes, mover a janela no Windows, ou nada nos outros sistemas.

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

Começou a partir do [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) no commit [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). Usa [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component) e [Maple Mono](https://github.com/subframe7536/maple-font). Os temas embutidos usam a paleta [Rosé Pine](https://rosepinetheme.com/en/palette/) e outras. Todas as fontes, com licenças e atribuições completas, estão em [docs/NOTICE.md](NOTICE.md).

[Privacidade](../PRIVACY.md) · [Contribuir](../CONTRIBUTING.md) · [Changelog](../Changelog.md) · [GPL-3.0](../LICENSE)
