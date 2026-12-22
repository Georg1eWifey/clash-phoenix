<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">Um cliente de desktop nativo em Rust e GPUI para o Mihomo</p>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ja.md">日本語</a> · <a href="README_ko.md">한국어</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Tela Início do Clash Phoenix com controles de perfil e rede, modo de roteamento e gráficos ao vivo de upload e download">
</picture>

O Phoenix é um fork independente do [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev).
A interface de desktop é escrita em Rust. Suas oito páginas compartilham uma janela nativa,
uma busca rápida por teclado e uma visualização em tempo real do núcleo Mihomo em execução.

## Primeiros passos

1. Instale uma compilação a partir dos [lançamentos deste repositório](https://github.com/Georg1eWifey/clash-phoenix/releases)
   ou [compile a partir do código-fonte](#compilar-a-partir-do-código-fonte). No caso de um arquivo compactado, extraia o diretório inteiro antes de iniciar.
2. Em **Perfis**, cole uma URL de assinatura e clique em **Importar**, ou use **Novo → Local** para abrir um arquivo YAML.
   Selecione o perfil que deseja usar.
3. Abra **Proxies** para escolher um nó e testar sua latência. O modo **Regra** segue as regras de roteamento do seu perfil.
4. Em **Início**, ative **Proxy do Sistema** para aplicativos que respeitam as configurações de proxy do sistema operacional.
   O modo **TUN** exige privilégios adicionais e pode exigir o serviço.

O Phoenix tem seu próprio diretório de configuração. Para migrar, mantenha uma cópia dos seus arquivos existentes e
importe os perfis que utiliza. Encerre qualquer outro gerenciador de proxy antes de ativar o roteamento global do sistema.
Dois clientes podem disputar as mesmas portas, o proxy do sistema, o DNS, o dispositivo TUN ou o serviço privilegiado.

## Conheça a interface

- **Início** exibe tráfego ao vivo, memória do núcleo, conexões e status da rede. Passe o cursor sobre o gráfico para
  ver o horário e as taxas exatas. Alterne entre um, cinco e dez minutos, ou ative e desative a suavização.
- **Proxies** agrupa nós, lembra a seleção por perfil e oferece testes de latência, ordenação e cadeias.
- **Perfis** gerencia assinaturas, YAML, melhorias em JavaScript e regras específicas de cada perfil.
- **Conexões** permite inspecionar e encerrar sessões, reorganizar colunas e criar regras rápidas.
- **Regras** pesquisa no conjunto de regras ativo e lista provedores. **Logs** permite pausar e filtrar mensagens ao vivo.
- **Teste** verifica a disponibilidade pela rota atual. **Ajustes** reúne portas, DNS, o
  controlador, backups, atalhos de teclado, inicialização e aparência.

| Windows e Linux | macOS | Ação |
| --- | --- | --- |
| Ctrl+K | ⌘K | Encontrar página ou configuração |
| Ctrl+F | ⌘F | Focar a busca onde disponível |
| Ctrl+1 a Ctrl+8 | ⌘1 a ⌘8 | Abrir uma página na ordem da barra lateral |
| Ctrl+, | ⌘, | Abrir Ajustes |
| Ctrl+B | ⌘B | Mostrar ou ocultar a barra lateral |
| Ctrl+R | ⌘R | Atualizar a visualização atual |
| Ctrl+W | ⌘W | Fechar o painel |

Use **Ajustes → Modo do Tema** para seguir o sistema ou escolher Rosé Pine, Moon ou Dawn.
A marca do Phoenix acompanha a paleta e os destaques personalizados. A fonte Maple Mono NF vem incluída.
Pesquise por **Gráficos** na busca de configurações para ver o renderizador e o dispositivo. O GPUI usa Direct3D 11 no Windows,
wgpu com suporte a Vulkan e OpenGL no Linux, e Metal no macOS.

## Compilar a partir do código-fonte

Instale o Rust com rustup e os [pré-requisitos nativos da plataforma](../CONTRIBUTING.md#development-setup).
O Cargo usa a versão fixada em [rust-toolchain.toml](../rust-toolchain.toml).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

O último comando grava a saída em `target/release/dist`. Use `cargo xtask package --installer` para
instaladores por plataforma. A preparação baixa o núcleo, os utilitários de serviço e os bancos de dados geográficos.
Mantenha esses arquivos junto ao aplicativo. A compilação de desktop usa Cargo do início ao fim.

## Sobre este fork

O ponto de partida do projeto original foi [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c).
O Phoenix mantém a compatibilidade com os formatos de configuração e perfil, além do núcleo
[Mihomo](https://github.com/MetaCubeX/mihomo) e do [serviço](https://github.com/clash-verge-rev/clash-verge-service-ipc) distribuídos separadamente.
Utiliza [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component),
[Rosé Pine](https://rosepinetheme.com/en/palette/), [Maple Mono](https://github.com/subframe7536/maple-font)
e ícones Material. Veja [licenciamento e créditos](NOTICE.md).

[Privacidade](../PRIVACY.md) · [Medições de desempenho](../scripts/perf/GUIDE.md) ·
[Contribuir](../CONTRIBUTING.md) · [Alterações](../Changelog.md) · [GPL-3.0](../LICENSE)
