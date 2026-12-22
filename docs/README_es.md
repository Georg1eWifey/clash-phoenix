<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">Cliente de escritorio nativo para Mihomo escrito en Rust y GPUI</p>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_fa.md">فارسی</a> · <a href="README_ja.md">日本語</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Inicio de Clash Phoenix con controles de perfil y red, modo de enrutamiento y gráficos de subida y bajada en tiempo real">
</picture>

Phoenix es una bifurcación independiente de [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev).
La interfaz de escritorio está escrita en Rust. Sus ocho páginas comparten una ventana nativa,
un buscador por teclado y una vista en tiempo real del núcleo Mihomo en ejecución.

## Primeros pasos

1. Instala una compilación desde los [lanzamientos de este repositorio](https://github.com/Georg1eWifey/clash-phoenix/releases)
   o [compila desde el código fuente](#compilar-desde-el-código-fuente). Si descargas un archivo comprimido, extrae el directorio completo antes de abrirlo.
2. En **Perfiles**, pega una URL de suscripción y elige **Importar**, o usa **Nuevo → Local** para abrir un archivo YAML.
   Selecciona el perfil que quieras usar.
3. Abre **Proxies** para elegir un nodo y comprobar su latencia. El modo **Reglas** sigue las reglas de enrutamiento de tu perfil.
4. En **Inicio**, activa **Proxy del sistema** para las aplicaciones que respetan la configuración de proxy del sistema operativo.
   **TUN** requiere privilegios adicionales y puede requerir el servicio.

Phoenix utiliza su propio directorio de configuración. Para migrar, conserva una copia de tus archivos actuales e
importa los perfiles que utilices. Cierra cualquier otro gestor de proxies antes de activar el enrutamiento global del sistema.
Dos clientes pueden competir por los mismos puertos, el proxy del sistema, el DNS, el dispositivo TUN o el servicio con privilegios.

## Recorrido por la interfaz

- **Inicio** muestra el tráfico en tiempo real, la memoria del núcleo, las conexiones y el estado de la red. Pasa el cursor sobre el gráfico para
  ver la marca de tiempo y las velocidades exactas. Cambia entre intervalos de uno, cinco y diez minutos, o activa y desactiva el suavizado.
- **Proxies** agrupa nodos, recuerda la selección de cada perfil y admite pruebas de latencia, ordenación y cadenas.
- **Perfiles** gestiona suscripciones, archivos YAML, mejoras en JavaScript y reglas específicas por perfil.
- **Conexiones** permite inspeccionar y cerrar sesiones, organizar columnas y crear reglas rápidas.
- **Reglas** busca en el conjunto de reglas activo y lista los proveedores. **Registros** permite pausar y filtrar los mensajes en directo.
- **Pruebas** comprueba la disponibilidad a través de la ruta actual. **Ajustes** incluye puertos, DNS, el
  controlador, copias de seguridad, atajos de teclado, inicio automático y apariencia.

| Windows y Linux | macOS | Acción |
| --- | --- | --- |
| Ctrl+K | ⌘K | Buscar una página o un ajuste |
| Ctrl+F | ⌘F | Enfocar la búsqueda donde esté disponible |
| Ctrl+1 a Ctrl+8 | ⌘1 a ⌘8 | Abrir una página según el orden de la barra lateral |
| Ctrl+, | ⌘, | Abrir Ajustes |
| Ctrl+B | ⌘B | Mostrar u ocultar la barra lateral |
| Ctrl+R | ⌘R | Actualizar la vista actual |
| Ctrl+W | ⌘W | Cerrar el panel |

Usa **Ajustes → Modo de tema** para seguir al sistema o elegir Rosé Pine, Moon o Dawn.
El emblema de Phoenix se adapta a la paleta y a los acentos personalizados. Maple Mono NF viene incluida.
Busca **Gráficos** en la búsqueda de ajustes para ver el renderizador y el dispositivo. GPUI utiliza Direct3D 11 en Windows,
wgpu con soporte para Vulkan y OpenGL en Linux, y Metal en macOS.

## Compilar desde el código fuente

Instala Rust con rustup y los [requisitos nativos de la plataforma](../CONTRIBUTING.md#development-setup).
Cargo utiliza la versión fijada en [rust-toolchain.toml](../rust-toolchain.toml).

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

El último comando escribe la salida en `target/release/dist`. Usa `cargo xtask package --installer` para
generar instaladores de cada plataforma. La preparación descarga el núcleo, los componentes auxiliares del servicio y las bases de datos geográficas.
Mantén estos archivos junto a la aplicación. La compilación de escritorio usa Cargo de principio a fin.

## Acerca de esta bifurcación

El punto de partida del proyecto original fue [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c).
Phoenix conserva la compatibilidad con los formatos de configuración y perfiles, así como el núcleo
[Mihomo](https://github.com/MetaCubeX/mihomo) y el [servicio](https://github.com/clash-verge-rev/clash-verge-service-ipc), que se distribuyen por separado.
Utiliza [GPUI](https://github.com/zed-industries/gpui), [GPUI Component](https://github.com/longbridge/gpui-component),
[Rosé Pine](https://rosepinetheme.com/en/palette/), [Maple Mono](https://github.com/subframe7536/maple-font)
e iconos de Material. Consulta las [licencias y créditos](NOTICE.md).

[Privacidad](../PRIVACY.md) · [Mediciones de rendimiento](../scripts/perf/GUIDE.md) ·
[Contribuir](../CONTRIBUTING.md) · [Cambios](../Changelog.md) · [GPL-3.0](../LICENSE)
