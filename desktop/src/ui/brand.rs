//! One SVG supplies the native window, navigation and built-in tray icons.
use super::style::{Scheme, luminance};
use crate::config::IVerge;
use anyhow::{Context as _, Result};
use gpui::{App, Global, Hsla, RenderImage, Rgba, WindowAppearance, rgb};
use gpui_component::ThemeMode;
use image::RgbaImage;
use phoenix_logging::{Type, logging};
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
            if let Err(error) = crate::core::tray::Tray::global().update_icon(&settings).await {
                logging!(warn, Type::Window, "Could not refresh the tray theme: {error}");
            }
        });
    }
}

/// The mark has no background, so tray colors must suit the taskbar rather than
/// the application theme.
fn tray_background() -> Rgba {
    #[cfg(windows)]
    let dark = {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|key| key.get_value::<u32, _>("SystemUsesLightTheme"))
            .map_or(true, |light| light == 0)
    };
    #[cfg(not(windows))]
    let dark = SYSTEM_DARK.load(Ordering::Relaxed);
    rgb(if dark { 0x1c1c1c } else { 0xeeeeee })
}

#[derive(Clone, Copy)]
pub(crate) enum Badge {
    Proxy,
    Tun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Colors {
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
    fn new(scheme: Scheme, bg: Rgba) -> Self {
        let fg = bg.blend(scheme.foreground.to_rgb());
        let ink = [fg, rgb(scheme.palette.text), rgb(0xffffff)]
            .into_iter()
            .find(|ink| contrast(*ink, bg) >= 3.)
            .unwrap_or_else(|| rgb(0x000000));
        let legible = |fill: Hsla| {
            let requested = bg.blend(fill.to_rgb());
            for step in 0..=20 {
                let candidate = packed(requested.blend(Rgba {
                    a: step as f32 / 20.,
                    ..ink
                }));
                if contrast(rgb(candidate), bg) >= 3. {
                    return candidate;
                }
            }
            packed(ink)
        };
        Self {
            wing: legible(scheme.primary),
            feather: legible(scheme.danger),
            body: legible(scheme.secondary),
            proxy: legible(scheme.success),
            tun: legible(scheme.warning),
        }
    }

    fn svg(self, badge: Option<Badge>, mono: bool) -> String {
        use std::fmt::Write as _;
        let paint = |color: u32| if mono { 0 } else { color };
        let badge = badge.map(|badge| match badge {
            Badge::Proxy => (r#"<circle cx="376" cy="394" r="60""#, self.proxy),
            Badge::Tun => (
                r#"<path d="M376 318 438 344V380Q438 426 376 456 314 426 314 380V344Z""#,
                self.tun,
            ),
        });
        let mut svg = String::with_capacity(MARK.len() + 480);
        for line in MARK.lines() {
            let shape = line.trim_start();
            if shape == "</svg>"
                && let Some((outline, color)) = badge
            {
                let _ = writeln!(svg, r##"</g>{outline} fill="#{:06x}"/>"##, paint(color));
            }
            let color = [("wing", self.wing), ("body", self.body), ("feather", self.feather)]
                .into_iter()
                .find_map(|(id, color)| {
                    line.split_once("id=\"")
                        .and_then(|(_, tail)| (tail.split('"').next() == Some(id)).then_some(color))
                });
            if let Some(color) = color
                && let Some((start, end)) = line.split_once("fill=\"#")
                && let Some((_, end)) = end.split_once('"')
            {
                let _ = writeln!(svg, "{start}fill=\"#{:06x}\"{end}", paint(color));
            } else {
                let _ = writeln!(svg, "{line}");
            }
            // Cut a gap around the badge so it stays distinct on any background.
            if shape.starts_with("<svg ")
                && let Some((outline, _)) = badge
            {
                let _ = writeln!(
                    svg,
                    r##"<mask id="gap" maskUnits="userSpaceOnUse" x="0" y="0" width="512" height="512"><path fill="#fff" d="M0 0H512V512H0Z"/>{outline} fill="#000" stroke="#000" stroke-width="40"/></mask><g mask="url(#gap)">"##
                );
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

fn scheme(config: &IVerge) -> Scheme {
    let mode = if SYSTEM_DARK.load(Ordering::Relaxed) {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Scheme::resolve(config, mode)
}

#[cfg(target_os = "linux")]
pub(crate) fn raster(config: &IVerge, size: u32) -> Result<RgbaImage> {
    let scheme = scheme(config);
    Colors::new(scheme, rgb(scheme.palette.surface)).render(size, None, false)
}

pub(crate) fn tray(config: &IVerge, size: u32, badge: Option<Badge>, mono: bool) -> Result<RgbaImage> {
    Colors::new(scheme(config), tray_background()).render(size, badge, mono)
}

struct Brand {
    colors: Colors,
    sidebar: Arc<RenderImage>,
}
impl Global for Brand {}

pub(super) fn install(scheme: Scheme, cx: &mut App) {
    let colors = Colors::new(scheme, rgb(scheme.palette.surface));
    if cx.try_global::<Brand>().is_some_and(|brand| brand.colors == colors) {
        return;
    }
    let mut pixels = match colors.render(128, None, false) {
        Ok(image) => image,
        Err(error) => {
            logging!(warn, Type::Window, "Could not paint themed Phoenix icon: {error}");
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
        logging!(warn, Type::Window, "Could not set Phoenix title icon: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ColorScheme, IVergeTheme};

    #[test]
    fn icon_covers_themed_and_monochrome_status_variants() -> Result<()> {
        for mode in ["dark", "moon", "light"] {
            let config = IVerge {
                theme_mode: Some(mode.into()),
                ..Default::default()
            };
            let scheme = Scheme::resolve(&config, ThemeMode::Dark);
            for bg in [scheme.palette.surface, 0x1c1c1c, 0xeeeeee].map(rgb) {
                let colors = Colors::new(scheme, bg);
                for fill in [colors.wing, colors.body, colors.feather, colors.proxy, colors.tun] {
                    assert!(contrast(rgb(fill), bg) >= 3.0);
                }
            }
            let colors = Colors::new(scheme, rgb(scheme.palette.surface));
            let logo = colors.render(64, None, false)?;
            for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63)] {
                assert_eq!(logo.get_pixel(x, y).0[3], 0);
            }
            let has = |image: &RgbaImage, color: u32| {
                image
                    .pixels()
                    .any(|p| u32::from_be_bytes(p.0) >> 8 == color && p.0[3] == 255)
            };
            for color in [colors.wing, colors.body, colors.feather] {
                assert!(has(&logo, color));
            }
            for (badge, color) in [(Badge::Proxy, colors.proxy), (Badge::Tun, colors.tun)] {
                let image = colors.render(64, Some(badge), false)?;
                assert!(has(&image, color));
                // A badge touching the edge would be clipped by the view box.
                assert!((40..64).all(|i| image.get_pixel(i, 63).0[3] == 0 && image.get_pixel(63, i).0[3] == 0));
            }
            let mask = colors.render(32, None, true)?;
            assert!(mask.pixels().all(|p| p.0[..3] == [0; 3]));
            assert!(mask.pixels().any(|p| p.0[3] > 0));
        }
        Ok(())
    }

    #[test]
    fn icon_follows_all_presets_and_custom_schemes_with_contrast() -> Result<()> {
        let mut distinct_logos = std::collections::HashSet::new();
        for preset in super::super::style::presets() {
            let config = IVerge {
                theme_mode: Some(preset.id.as_str().into()),
                ..Default::default()
            };
            let scheme = Scheme::resolve(&config, ThemeMode::Dark);
            for bg in [scheme.palette.surface, 0x1c1c1c, 0xeeeeee].map(rgb) {
                let colors = Colors::new(scheme, bg);
                for fill in [colors.wing, colors.body, colors.feather, colors.proxy, colors.tun] {
                    assert!(
                        contrast(rgb(fill), bg) >= 3.0,
                        "preset {} failed logo contrast on {:06x}",
                        preset.id,
                        packed(bg)
                    );
                }
            }
            let colors = Colors::new(scheme, rgb(scheme.palette.surface));
            distinct_logos.insert((colors.wing, colors.body, colors.feather));
        }
        assert!(distinct_logos.len() >= 12);

        let custom = ColorScheme {
            id: "custom:ember".to_owned(),
            name: "Ember".to_owned(),
            dark: true,
            colors: [
                0x120d0c, 0x1c1412, 0xff6b35, 0xf7c59f, 0xfff5ee, 0xc2a89c, 0x4ecdc4, 0xffe66d, 0xff3b30, 0x70e000,
            ],
        };
        let config = IVerge {
            theme_mode: Some("custom:ember".into()),
            theme_setting: Some(IVergeTheme {
                custom_schemes: vec![custom],
                ..Default::default()
            }),
            ..Default::default()
        };
        let scheme = Scheme::resolve(&config, ThemeMode::Light);
        let colors = Colors::new(scheme, rgb(scheme.palette.surface));
        assert_eq!(colors.wing, 0xff6b35);
        assert_eq!(colors.body, 0xf7c59f);
        assert_eq!(colors.feather, 0xff3b30);
        let rendered = tray(&config, 32, Some(Badge::Proxy), false)?;
        assert_eq!(rendered.dimensions(), (32, 32));
        Ok(())
    }
}
