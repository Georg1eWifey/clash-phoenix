<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_fa.md">فارسی</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

Hice un fork de [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) y cambié la interfaz de Tauri/React por Rust nativo y GPUI. Por debajo sigue corriendo Mihomo y mantiene los mismos formatos de configuración y perfiles.

Medido en un equipo con Windows 11 (RTX 4070 SUPER) frente a la versión original de Tauri: Hogar queda lista en 220 ms frente a 577 ms y usa unos 81 MiB frente a 263 MiB de memoria. Una lista de 100k reglas aparece en 345 ms frente a 1,015 ms. Eso es solo en una máquina; el método está en [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md).

## Instalación

Descarga una compilación desde [Releases](https://github.com/Georg1eWifey/clash-phoenix/releases):

- Windows: `setup.exe` (x64, arm64). No está firmado, así que SmartScreen puede mostrar un aviso.
- macOS: `.dmg` (Intel, Apple Silicon). No está notarizado, así que Gatekeeper se quejará al abrirlo por primera vez.
- Linux: `.deb` y `.rpm` (x64, arm64, armv7). La compilación para armv7 solo funciona en Wayland.

La app busca actualizaciones una vez al día, las descarga en segundo plano y muestra un botón en la barra lateral cuando hay una lista para instalar. Puedes desactivarlo en Ajustes. Linux se probó en una máquina virtual con Sway en Wayland nativo. Hyprland y macOS no se han probado a mano.

Cierra cualquier otro gestor de proxies antes de activar el proxy del sistema o TUN, o se pelearán por los puertos, el DNS, TUN y el servicio. Phoenix usa su propio directorio de configuración (`io.github.georg1ewifey.clash-phoenix`) y no toca el de Verge, así que importa tus perfiles si vienes de ahí.

## Atajos

| Windows / Linux | macOS | Acción |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | Ir a una página o un ajuste |
| `Ctrl+F` | `⌘F` | Enfocar la búsqueda en la página actual |
| `Ctrl+1` a `Ctrl+8` | `⌘1` a `⌘8` | Cambiar de página según el orden de la barra lateral |
| `Ctrl+,` | `⌘,` | Abrir Ajustes |
| `Ctrl+B` | `⌘B` | Mostrar u ocultar la barra lateral |
| `Ctrl+W` | `⌘W` | Ocultar ventana en la bandeja |

## Compilar

Instala Rust con rustup (la versión está fijada en [rust-toolchain.toml](../rust-toolchain.toml)) y las dependencias nativas que figuran en [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` descarga Mihomo y los archivos de ejecución incluidos (utilidades del servicio, bases de datos geo); déjalos junto al binario. `package` genera un archivo portable (o un paquete `.app` en macOS) en `target/release/dist`. Pasa `--installer` si también quieres los instaladores de cada plataforma.

Al subir una etiqueta de versión, GitHub Actions compila y publica todos los destinos; consulta [Publicación](../CONTRIBUTING.md#releasing).

## Créditos

Fork de [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) en el commit [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c). Usa [Mihomo](https://github.com/MetaCubeX/mihomo), [clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc), [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component), [Rosé Pine](https://rosepinetheme.com/en/palette/) y [Maple Mono](https://github.com/subframe7536/maple-font). Las licencias y atribuciones completas están en [docs/NOTICE.md](NOTICE.md).

[Privacidad](../PRIVACY.md) · [Contribuir](../CONTRIBUTING.md) · [Cambios](../Changelog.md) · [GPL-3.0](../LICENSE)
