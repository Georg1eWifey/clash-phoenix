//! One SVG supplies the native window, navigation and built-in tray icons.
use super::style::{Scheme, luminance};
use crate::config::IVerge;
use anyhow::{Context as _, Result};
use gpui::{App, Global, Hsla, RenderImage, Rgba, WindowAppearance, rgb};
use gpui_component::ThemeMode;
use image::RgbaImage;
use resvg::{tiny_skia, usvg};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const MARK: &str = include_str!("../../icons/phoenix.svg");
static SYSTEM_DARK: AtomicBool = AtomicBool::new(false);

/// The tray may be created before any window, including on silent startup.
pub(crate) fn system_appearance(appearance: WindowAppearance) {
    let dark = ThemeMode::from(appearance).is_dark();
    if SYSTEM_DARK.swap(dark, Ordering::Relaxed) != dark && crate::core::tray::has_main_tray() {
        crate::AsyncHandler::spawn(|| async {
            let settings = crate::config::Config::verge().await.data_arc();
            if !matches!(settings.theme_mode.as_deref(), Some("dark" | "light" | "moon"))
                && let Err(error) = crate::core::tray::Tray::global().update_icon(&settings).await
            {
                log::warn!("Could not refresh the tray theme: {error}");
            }
        });
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Badge {
    Proxy,
    Tun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Colors {
    edge: u32,
    tile: u32,
    wing: u32,
    body: u32,
    feather: u32,
    proxy: u32,
    tun: u32,
}

fn packed(color: Rgba) -> u32 {
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    byte(color.r) << 16 | byte(color.g) << 8 | byte(color.b)
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Colors {
    fn new(scheme: Scheme) -> Self {
        let p = scheme.palette;
        let bg = rgb(p.surface);
        let fg = bg.blend(scheme.foreground.to_rgb());
        let ink = if contrast(fg, bg) >= 3. { fg } else { rgb(p.text) };
        let legible = |fill: Hsla| {
            let requested = bg.blend(fill.to_rgb());
            for step in 0..=10 {
                let color = requested.blend(Rgba {
                    a: step as f32 / 10.,
                    ..ink
                });
                if contrast(color, bg) >= 3. {
                    return packed(color);
                }
            }
            packed(ink)
        };
        Self {
            edge: p.highlight_med,
            tile: p.surface,
            wing: legible(scheme.primary),
            feather: legible(scheme.danger),
            body: legible(scheme.secondary),
            proxy: legible(scheme.success),
            tun: legible(scheme.warning),
        }
    }

    fn svg(self, badge: Option<Badge>, mono: bool) -> String {
        use std::fmt::Write as _;
        let mut svg = String::with_capacity(MARK.len() + 120);
        for line in MARK.lines() {
            let shape = line.trim_start();
            if mono && shape.starts_with("<rect ") {
                continue;
            }
            if shape == "</svg>"
                && let Some(badge) = badge
            {
                let color = match badge {
                    Badge::Proxy => self.proxy,
                    Badge::Tun => self.tun,
                };
                let (cx, cy, stroke, radius, fill) = if mono {
                    (418, 410, 0, 60, 0)
                } else {
                    (408, 408, 24, 68, color)
                };
                let mark = match badge {
                    Badge::Proxy => format!(r#"<circle cx="{cx}" cy="{cy}" r="{radius}""#),
                    Badge::Tun => r#"<path d="M408 335 475 363V401Q475 451 408 484 341 451 341 401V363Z""#.to_owned(),
                };
                let _ = writeln!(
                    svg,
                    r##"{mark} fill="#{fill:06x}" stroke="#{:06x}" stroke-width="{stroke}"/>"##,
                    self.tile
                );
            }
            let color = [
                ("edge", self.edge),
                ("tile", self.tile),
                ("wing", self.wing),
                ("body", self.body),
                ("feather", self.feather),
            ]
            .into_iter()
            .find_map(|(id, color)| {
                line.split_once("id=\"")
                    .and_then(|(_, tail)| (tail.split('"').next() == Some(id)).then_some(color))
            });
            if let Some(color) = color
                && let Some((start, end)) = line.split_once("fill=\"#")
                && let Some((_, end)) = end.split_once('"')
            {
                let color = if mono { 0 } else { color };
                let _ = writeln!(svg, "{start}fill=\"#{color:06x}\"{end}");
            } else if mono && shape.starts_with("<svg ") {
                let _ = writeln!(svg, "{}", line.replace("0 0 512 512", "50 42 428 428"));
            } else {
                let _ = writeln!(svg, "{line}");
            }
        }
        svg
    }

    fn render(self, size: u32, badge: Option<Badge>, mono: bool) -> Result<RgbaImage> {
        let tree = usvg::Tree::from_str(&self.svg(badge, mono), &usvg::Options::default())?;
        let mut pixmap = tiny_skia::Pixmap::new(size, size).context("invalid icon dimensions")?;
        let scale = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let pixels = pixmap
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let c = pixel.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        RgbaImage::from_raw(size, size, pixels).context("invalid icon pixels")
    }
}

pub(crate) fn raster(config: &IVerge, size: u32, badge: Option<Badge>, mono: bool) -> Result<RgbaImage> {
    let mode = if SYSTEM_DARK.load(Ordering::Relaxed) {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Colors::new(Scheme::resolve(config, mode)).render(size, badge, mono)
}

struct Brand {
    colors: Colors,
    sidebar: Arc<RenderImage>,
}
impl Global for Brand {}

pub(super) fn install(scheme: Scheme, cx: &mut App) {
    let colors = Colors::new(scheme);
    if cx.try_global::<Brand>().is_some_and(|brand| brand.colors == colors) {
        return;
    }
    let mut pixels = match colors.render(128, None, false) {
        Ok(image) => image,
        Err(error) => {
            log::warn!("Could not paint themed Phoenix icon: {error}");
            return;
        }
    };
    // The native image API expects straight BGRA, while tray-icon uses RGBA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let sidebar = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
    if let Some(old) = cx.try_global::<Brand>().map(|brand| Arc::clone(&brand.sidebar)) {
        cx.defer(move |cx| cx.drop_image(old, None));
    }
    cx.set_global(Brand { colors, sidebar });
}

pub(super) fn image(cx: &App) -> gpui::ImageSource {
    cx.try_global::<Brand>().map_or_else(
        || "interface/phoenix.png".into(),
        |brand| Arc::clone(&brand.sidebar).into(),
    )
}

#[cfg(windows)]
pub(crate) fn set_window_icon(hwnd: isize, scale: f32, cx: &App) {
    use std::cell::RefCell;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, DestroyIcon, HICON, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, SendMessageW, WM_SETICON,
    };
    struct OwnedIcon(HICON);
    impl Drop for OwnedIcon {
        fn drop(&mut self) {
            // Only handles allocated here are owned. The class default is shared.
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
    struct NativeIcons {
        colors: Colors,
        small: OwnedIcon,
        large: OwnedIcon,
        size: u32,
    }
    thread_local! {static ICONS: RefCell<Option<NativeIcons>> = const {RefCell::new(None)};}
    let Some(colors) = cx.try_global::<Brand>().map(|brand| brand.colors) else {
        return;
    };
    let size = (16. * scale).round().clamp(16., 128.) as u32;
    let make = |side: u32| -> Result<OwnedIcon> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        colors
            .render(side, None, false)?
            .write_to(&mut bytes, image::ImageFormat::Png)?;
        let bytes = bytes.into_inner();
        // Windows accepts PNG payloads for modern icon resources and copies them.
        let icon = unsafe {
            CreateIconFromResourceEx(
                bytes.as_ptr(),
                bytes.len() as u32,
                1,
                0x0003_0000,
                side as i32,
                side as i32,
                LR_DEFAULTCOLOR,
            )
        };
        if icon.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(OwnedIcon(icon))
    };
    let result = ICONS.with_borrow_mut(|icons| -> Result<()> {
        let replacement = if icons
            .as_ref()
            .is_some_and(|old| old.colors == colors && old.size == size)
        {
            None
        } else {
            Some(NativeIcons {
                colors,
                small: make(size)?,
                large: make(size * 2)?,
                size,
            })
        };
        let current = replacement.as_ref().or(icons.as_ref()).context("no icon")?;
        // Both handles must remain live through WM_SETICON. The only window
        // using them is Phoenix's dashboard, on this thread.
        unsafe {
            SendMessageW(hwnd as _, WM_SETICON, ICON_SMALL as usize, current.small.0 as isize);
            SendMessageW(hwnd as _, WM_SETICON, ICON_BIG as usize, current.large.0 as isize);
        }
        if replacement.is_some() {
            *icons = replacement;
        }
        Ok(())
    });
    if let Err(error) = result {
        log::warn!("Could not set Phoenix title icon: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_covers_themed_and_monochrome_status_variants() -> Result<()> {
        for mode in ["dark", "moon", "light"] {
            let config = IVerge {
                theme_mode: Some(mode.into()),
                ..Default::default()
            };
            let colors = Colors::new(Scheme::resolve(&config, ThemeMode::Dark));
            for fill in [colors.wing, colors.body, colors.feather] {
                assert!(contrast(rgb(fill), rgb(colors.tile)) > 2.98);
            }
            let logo = colors.render(64, None, false)?;
            assert_eq!(logo.get_pixel(0, 0).0[3], 0);
            for color in [colors.tile, colors.wing, colors.body, colors.feather] {
                assert!(
                    logo.pixels()
                        .any(|p| u32::from_be_bytes(p.0) >> 8 == color && p.0[3] == 255)
                );
            }
            let proxy = colors.render(64, Some(Badge::Proxy), false)?;
            let tun = colors.render(64, Some(Badge::Tun), false)?;
            assert_ne!(logo, proxy);
            assert_ne!(proxy, tun);
            let mask = colors.render(32, None, true)?;
            assert!(mask.pixels().all(|p| p.0[..3] == [0; 3]));
            assert!(mask.pixels().any(|p| p.0[3] > 0));
        }
        Ok(())
    }
}
