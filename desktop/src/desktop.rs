//! GPUI owns windows, clipboard and tray resources. Tokio never touches a GPUI entity.
use crate::{
    AsyncHandler,
    config::Config,
    core::{handle::Handle, hotkey::Hotkey, lightweight, logger::Logger, notification::FrontendEvent},
    feat,
    ui::{Snapshot, Store, Workspace},
    utils::{
        dirs, resolve, server, startup,
        window_manager::{WindowManager, WindowState},
    },
};
use anyhow::{Context as _, Result};
use gpui::{
    App, AppContext as _, AsyncApp, ClipboardItem, Entity, GraphicalEnvironment, QuitMode, Task, TaskExt as _,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, WindowingRequest, px, size,
};
use gpui_component::{Root, Theme, ThemeMode, ThemeRegistry};
use phoenix_logging::{Type, logging};
use std::{
    process::ExitCode,
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::oneshot;

#[derive(rust_embed::RustEmbed)]
#[folder = "assets/material/"]
struct Material;

#[derive(rust_embed::RustEmbed)]
#[folder = "assets/interface/"]
struct Interface;

struct Assets;

const APP_ICON: &[u8] = include_bytes!("../icons/128x128.png");

impl gpui::AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if path == "interface/phoenix.png" {
            return Ok(Some(std::borrow::Cow::Borrowed(APP_ICON)));
        }
        if let Some(name) = path.strip_prefix("material/") {
            return Ok(Material::get(name).map(|file| file.data));
        }
        if let Some(name) = path.strip_prefix("interface/") {
            return Ok(Interface::get(name).map(|file| file.data));
        }
        gpui_kit_assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<gpui::SharedString>> {
        if path.starts_with("material") || path.starts_with("interface") {
            return Ok(Material::iter()
                .map(|name| format!("material/{name}"))
                .chain(Interface::iter().map(|name| format!("interface/{name}")))
                .filter(|name| name.starts_with(path))
                .map(Into::into)
                .collect());
        }
        gpui_kit_assets::Assets.list(path)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum WindowAction {
    Show,
    Toggle,
    Hide,
    Destroy,
}

enum Event {
    Main(Box<dyn FnOnce() + Send>),
    PrepareGraphics,
    Clipboard(String, oneshot::Sender<()>),
    Window(WindowAction, Option<oneshot::Sender<bool>>),
    Changed(FrontendEvent),
    Navigate(crate::ui::Page),
    CoreSettings,
    Titlebar,
    SystemSettings(bool),
    TestList,
    Notice(String, bool),
    SystemNotification(gpui::SystemNotification),
    Exit { restart: bool },
}

static SENDER: OnceLock<async_channel::Sender<Event>> = OnceLock::new();
static FAILED: AtomicBool = AtomicBool::new(false);

fn send(event: Event) -> Result<()> {
    SENDER
        .get()
        .context("desktop is not running")?
        .try_send(event)
        .map_err(|_| anyhow::anyhow!("desktop has stopped"))
}

pub(crate) fn dispatch(f: impl FnOnce() + Send + 'static) -> Result<()> {
    send(Event::Main(Box::new(f)))
}

pub(crate) fn open_system_settings(tun: bool) {
    let _ = send(Event::SystemSettings(tun));
}

pub(crate) fn open_test_list() {
    let _ = send(Event::TestList);
}

pub(crate) fn refresh_titlebar() {
    let _ = send(Event::Titlebar);
}

#[cfg(windows)]
fn colorref(color: gpui::Hsla) -> u32 {
    let value = color.to_rgb();
    let byte = |component: f32| (component.clamp(0., 1.) * 255.).round() as u32;
    byte(value.r) | (byte(value.g) << 8) | (byte(value.b) << 16)
}

/// Keep Windows' native resize, system menu and snap controls. Older Windows
/// builds ignore the explicit caption attributes and still honor dark mode.
#[cfg(windows)]
pub(crate) fn match_titlebar(window: &Window, cx: &App) {
    use gpui_component::ActiveTheme as _;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    crate::ui::brand::set_window_icon(handle.hwnd.get(), window.scale_factor(), cx);
    let theme = cx.theme();
    let surface = colorref(theme.sidebar);
    for (attribute, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(theme.is_dark())),
        (DWMWA_CAPTION_COLOR, surface),
        (DWMWA_TEXT_COLOR, colorref(theme.foreground)),
        (DWMWA_BORDER_COLOR, surface),
    ] {
        // Both BOOL and COLORREF are 32 bits. The borrowed HWND is live
        // throughout these synchronous calls on its owning UI thread.
        let status = unsafe {
            DwmSetWindowAttribute(
                handle.hwnd.get() as _,
                attribute as _,
                std::ptr::from_ref(&value).cast(),
                size_of::<u32>() as _,
            )
        };
        if status < 0 {
            logging!(
                debug,
                Type::Window,
                "DWM attribute {attribute} unavailable: {status:#x}"
            );
        }
    }
}

#[cfg(not(windows))]
pub(crate) const fn match_titlebar(_: &Window, _: &App) {}

pub(crate) fn open_core_settings() {
    let _ = send(Event::CoreSettings);
}

pub(crate) fn navigate(page: crate::ui::Page) {
    let _ = send(Event::Navigate(page));
}

pub(crate) fn publish(event: FrontendEvent) {
    let _ = send(Event::Changed(event));
}

pub(crate) fn notice(message: String, error: bool) {
    let _ = send(Event::Notice(message, error));
}

/// Stable per-event tags allow the OS to replace outdated state changes.
pub(crate) fn system_notification(tag: &'static str, title: String, body: String) -> Result<()> {
    if is_preview() {
        return Ok(());
    }
    send(Event::SystemNotification(gpui::SystemNotification {
        tag: tag.into(),
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    }))
}

pub(crate) async fn copy_text(text: String) -> Result<()> {
    let (tx, rx) = oneshot::channel();
    send(Event::Clipboard(text, tx))?;
    Ok(rx.await?)
}

pub(crate) fn prepare_graphics() {
    let _ = send(Event::PrepareGraphics);
}

pub(crate) fn window(action: WindowAction) {
    let _ = send(Event::Window(action, None));
}

pub(crate) async fn request_window(action: WindowAction) -> bool {
    let (tx, rx) = oneshot::channel();
    send(Event::Window(action, Some(tx))).is_ok() && rx.await.unwrap_or(false)
}

pub(crate) fn exit(restart: bool) {
    let _ = send(Event::Exit { restart });
}

pub(crate) fn is_preview() -> bool {
    cfg!(feature = "ui-test") && std::env::var_os("CVR_UI_TEST_HOME").is_some()
}

#[cfg(feature = "ui-test")]
pub(crate) fn milestone(label: &str) {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    if is_preview() {
        eprintln!(
            "{} {} us",
            label,
            START.get_or_init(std::time::Instant::now).elapsed().as_micros()
        );
    }
}

/// gpui-component picks its default monospace font by resolving a family that
/// is never installed. DirectWrite refreshes the whole system font collection
/// on each miss, about 40 ms of startup, for a default `style::apply` replaces
/// before anything is drawn. Starting from GPUI's virtual family skips it.
fn init_controls(cx: &mut App) {
    let mut theme = Theme::default();
    theme.mono_font_family = ".SystemUIFont".into();
    cx.set_global(theme);
    gpui_component::init(cx);
    // `init` only links the registered themes when it creates the global itself.
    let registry = ThemeRegistry::global(cx);
    let light = Rc::clone(registry.default_light_theme());
    let dark = Rc::clone(registry.default_dark_theme());
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    Theme::change(ThemeMode::Light, None, cx);
}

/// A graphics session keeps a thread waking on every display refresh, and may
/// hold the driver's device and memory, so on Windows it lives only while a
/// window is open. Other platforms connect to their display once, at launch.
fn attach_graphics(cx: &AsyncApp) -> Task<Result<()>> {
    cx.update(|cx| {
        if !cfg!(windows) || cx.graphical_environment().is_some() {
            return Task::ready(Ok(()));
        }
        cx.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()))
    })
}

fn release_graphics(cx: &AsyncApp) {
    cx.update(|cx| {
        if cfg!(windows) && cx.graphical_environment().is_some() {
            cx.request_windowing(WindowingRequest::Headless).detach_and_log_err(cx);
        }
    });
}

/// Capture timings without asking GPUI for additional frames. Write only after
/// the measurement so disk I/O does not add latency to the render loop.
#[cfg(feature = "frame-metrics")]
fn collect_frame_timings(cx: &App) {
    use gpui::profiler::{FrameEvent, FrameTimingCollector, set_trace_enabled};
    use std::io::Write as _;
    let start = std::time::Instant::now();
    let mut events = FrameTimingCollector::new();
    set_trace_enabled(true);
    cx.on_app_quit(move |_| {
        let frames = events.collect_unseen();
        // Disabling the profiler clears its ring buffer.
        set_trace_enabled(false);
        async move {
            let write = || -> Result<()> {
                let output = dirs::app_home_dir()?.join("frames.csv");
                let mut output = std::io::BufWriter::new(std::fs::File::create(output)?);
                writeln!(output, "present_us,draw_us,submit_us,invalidations")?;
                let mut draw = None;
                for event in frames {
                    match event {
                        FrameEvent::Draw(frame) => draw = Some(frame),
                        FrameEvent::Present(present) => {
                            if let Some(frame) = draw.take() {
                                writeln!(
                                    output,
                                    "{},{},{},{}",
                                    present.present_end.saturating_duration_since(start).as_micros(),
                                    frame.draw_end.duration_since(frame.draw_start).as_micros(),
                                    present.present_duration().as_micros(),
                                    frame.invalidations
                                )?;
                            }
                        }
                    }
                }
                output.flush()?;
                Ok(())
            };
            if let Err(error) = write() {
                eprintln!("Recording GPUI frame timings failed: {error:#}");
            }
        }
    })
    .detach();
}

pub(crate) fn run() -> ExitCode {
    let (tx, rx) = async_channel::unbounded();
    if SENDER.set(tx).is_err() {
        return ExitCode::FAILURE;
    }

    #[cfg(feature = "ui-test")]
    milestone("platform.start");
    let application = gpui_platform::application().with_assets(Assets);
    let application = if cfg!(windows) {
        application.with_windowing(WindowingRequest::Headless)
    } else {
        application
    };
    #[cfg(feature = "ui-test")]
    milestone("platform.ready");
    if !is_preview() {
        application.on_open_urls(|urls| {
            AsyncHandler::spawn(move || async move {
                for url in urls {
                    resolve::resolve_scheme(&url).await;
                }
            });
        });
        application.on_reopen(|_| {
            AsyncHandler::spawn(|| async {
                if !lightweight::exit_lightweight_mode().await {
                    WindowManager::show_main_window().await;
                }
            });
        });
    }
    application.run(move |cx| {
        #[cfg(feature = "ui-test")]
        milestone("launched");
        crate::ui::brand::system_appearance(cx.window_appearance());
        crate::ui::install_fonts(cx);
        #[cfg(feature = "ui-test")]
        milestone("fonts.ready");
        init_controls(cx);
        #[cfg(feature = "ui-test")]
        milestone("controls.ready");
        cx.set_quit_mode(QuitMode::Explicit);
        if !is_preview() {
            cx.set_app_identity(dirs::APP_ID, "Clash Phoenix");
            cx.on_system_notification_response(|_, _| {
                AsyncHandler::spawn(|| async {
                    if !lightweight::exit_lightweight_mode().await {
                        WindowManager::show_main_window().await;
                    }
                });
            });
        }
        #[cfg(feature = "frame-metrics")]
        if is_preview() {
            collect_frame_timings(cx);
        }
        cx.on_app_quit(|_| {
            if !is_preview() && !Handle::global().is_exiting() {
                Handle::global().set_is_exiting();
                server::shutdown_embedded_server();
                feat::clean_session_ending_with_hard_deadline();
            }
            Logger::global().flush_logs();
            async {}
        })
        .detach();
        cx.spawn(async move |cx| {
            let mut desktop = Desktop::default();
            while let Ok(event) = rx.recv().await {
                match event {
                    Event::Main(callback) => callback(),
                    Event::PrepareGraphics => {
                        if desktop.main.is_none() && desktop.graphics.is_none() {
                            desktop.graphics = Some(attach_graphics(cx));
                        }
                    }
                    Event::Clipboard(text, ack) => {
                        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
                        let _ = ack.send(());
                    }
                    Event::Window(action, ack) => {
                        let result = desktop.apply_window(action, cx).await;
                        if let Some(ack) = ack {
                            let _ = ack.send(result.is_ok());
                        }
                        if let Err(error) = result {
                            logging!(error, Type::Window, "Could not open dashboard: {error:#}");
                            FAILED.store(true, Ordering::Release);
                            startup::report_error(&error);
                            cx.update(|cx| cx.quit());
                            break;
                        }
                    }
                    Event::Titlebar => {
                        if let Some((handle, _)) = &desktop.main {
                            let _ = handle.update(cx, |root, window, cx| {
                                match_titlebar(window, cx);
                                // The language may have changed too.
                                crate::ui::apply_fallback_fonts(root);
                                cx.notify();
                            });
                        }
                    }
                    Event::SystemSettings(tun) => {
                        if let Some((handle, view)) = &desktop.main {
                            let _ = handle.update(cx, |_, window, cx| {
                                view.update(cx, |view, cx| view.open_system_settings(tun, window, cx));
                            });
                        }
                    }
                    Event::TestList => {
                        if let Some((handle, view)) = &desktop.main {
                            let _ = handle.update(cx, |_, window, cx| {
                                view.update(cx, |view, cx| view.open_test_list(window, cx));
                            });
                        }
                    }
                    Event::CoreSettings => {
                        if let Some((handle, view)) = &desktop.main {
                            let _ = handle.update(cx, |_, window, cx| {
                                view.update(cx, |view, cx| view.open_core_settings(window, cx));
                            });
                        } else {
                            desktop.show_core_settings = true;
                        }
                    }
                    Event::Navigate(page) => {
                        if let Some((handle, view)) = &desktop.main {
                            let _ = handle.update(cx, |_, window, cx| {
                                view.update(cx, |view, cx| view.navigate(page, window, cx));
                            });
                        } else {
                            desktop.next_page = Some(page);
                        }
                    }
                    Event::Changed(event) => {
                        if let Some((_, view)) = &desktop.main {
                            view.update(cx, |view, cx| view.changed(event, cx));
                        } else if let FrontendEvent::NoticeMessage { status, message } = event
                            && let Some(notice) = crate::ui::describe_notice(status, &message)
                        {
                            desktop.enqueue(notice);
                        }
                    }
                    Event::SystemNotification(notification) => {
                        cx.update(|cx| cx.show_system_notification(notification));
                    }
                    Event::Notice(text, error) => {
                        if let Some((_, view)) = &desktop.main {
                            view.update(cx, |view, cx| view.toast(text, error, cx));
                        } else {
                            desktop.enqueue((text, error));
                        }
                    }
                    Event::Exit { restart } => {
                        desktop.save_geometry(cx);
                        cx.update(|cx| if restart { cx.restart() } else { cx.quit() });
                        break;
                    }
                }
            }
        })
        .detach();
        if is_preview() {
            window(WindowAction::Show);
        } else {
            resolve::resolve_setup_async();
            resolve::resolve_setup_sync();
            #[cfg(target_os = "linux")]
            resolve::init_signal();
        }
    });
    if FAILED.load(Ordering::Acquire) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[derive(Default)]
struct Desktop {
    graphics: Option<Task<Result<()>>>,
    main: Option<(WindowHandle<Root>, Entity<Workspace>)>,
    pending: std::collections::VecDeque<(String, bool)>,
    next_page: Option<crate::ui::Page>,
    show_core_settings: bool,
}

impl Desktop {
    fn enqueue(&mut self, notice: (String, bool)) {
        if self.pending.back() == Some(&notice) {
            return;
        }
        if self.pending.len() == 32 {
            self.pending.pop_front();
        }
        self.pending.push_back(notice);
    }

    #[expect(clippy::future_not_send, reason = "GPUI window operations run on the main thread")]
    async fn apply_window(&mut self, action: WindowAction, cx: &mut AsyncApp) -> Result<()> {
        let action = match action {
            WindowAction::Toggle if WindowManager::get_main_window_state() == WindowState::VisibleFocused => {
                WindowAction::Hide
            }
            WindowAction::Toggle => WindowAction::Show,
            other => other,
        };
        if matches!(action, WindowAction::Show) {
            if let Some((handle, view)) = &self.main
                && handle
                    .update(cx, |_, window, cx| {
                        show(window, cx);
                        view.update(cx, |view, cx| view.resume(window, cx));
                    })
                    .is_ok()
            {
                WindowManager::changed(WindowState::VisibleFocused);
                lightweight::window_activated();
                return Ok(());
            }
            self.open(cx).await?;
            return Ok(());
        }
        if matches!(action, WindowAction::Hide) && !is_preview() && !crate::core::tray::has_main_tray() {
            if let Some((handle, _)) = &self.main {
                handle.update(cx, |_, window, _| window.minimize_window())?;
                WindowManager::changed(WindowState::Minimized);
            }
            return Ok(());
        }
        self.save_geometry(cx);
        let Some((handle, view)) = self.main.take() else {
            return Ok(());
        };
        view.update(cx, |view, cx| view.pause(cx));
        if matches!(action, WindowAction::Hide) {
            if is_preview() {
                cx.update(|cx| cx.quit());
                return Ok(());
            }
            WindowManager::changed(WindowState::Hidden);
            AsyncHandler::spawn(lightweight::add_light_weight_timer);
            if handle.update(cx, |_, window, cx| hide(window, cx)).unwrap_or_default() {
                self.main = Some((handle, view));
                return Ok(());
            }
        }
        WindowManager::changed(WindowState::NotExist);
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        release_graphics(cx);
        Ok(())
    }

    #[expect(clippy::future_not_send, reason = "GPUI window operations run on the main thread")]
    async fn open(&mut self, cx: &AsyncApp) -> Result<()> {
        let load_preferences = cx.update(|cx| !cx.has_global::<Store>());
        let model = tokio::spawn(async move {
            let (snapshot, preferences) = tokio::join!(Snapshot::read(), async {
                if load_preferences {
                    Some(Store::load().await)
                } else {
                    None
                }
            });
            (snapshot, load_geometry(), preferences)
        });
        // The model loads on the runtime meanwhile. A platform that cannot switch modes is
        // already connected, so only a failed open is an error.
        let graphics = self.graphics.take().unwrap_or_else(|| attach_graphics(cx)).await;
        #[cfg(feature = "ui-test")]
        milestone("renderer.ready");
        let (snapshot, geometry, preferences) = model.await?;
        if let Some(preferences) = preferences {
            cx.update(|cx| cx.set_global(preferences));
        }
        #[cfg(feature = "ui-test")]
        milestone("model.ready");
        let window_bounds = cx.update(|cx| {
            geometry
                .and_then(|g| g.bounds(cx))
                .unwrap_or_else(|| WindowBounds::centered(None, size(px(940.), px(700.)), cx))
        });
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            focus: !is_preview(),
            // Hover and chart inspection work without activating the window.
            // GPUI still draws on demand and applies power and thermal limits.
            inactive_frame_interval: None,
            window_min_size: Some(size(px(520.), px(520.))),
            app_id: Some(dirs::APP_ID.to_string()),
            titlebar: Some(TitlebarOptions {
                title: Some("Clash Phoenix".into()),
                // The page header carries the window buttons instead.
                appears_transparent: cfg!(windows),
                ..Default::default()
            }),
            // X11 accepts a per-window icon when the window is created.
            #[cfg(target_os = "linux")]
            icon: snapshot.window_icon(),
            ..Default::default()
        };
        let pending = std::mem::take(&mut self.pending);
        let next_page = self.next_page.take();
        let show_core_settings = std::mem::take(&mut self.show_core_settings);
        let (tx, rx) = oneshot::channel();
        let handle = cx
            .open_window(options, move |window, cx| {
                #[cfg(feature = "ui-test")]
                milestone("window.created");
                let view = cx.new(|cx| {
                    let mut view = Workspace::new(snapshot, window, cx);
                    if let Some(page) = next_page {
                        view.navigate(page, window, cx);
                    }
                    if show_core_settings {
                        crate::desktop::open_core_settings();
                    }
                    for (text, error) in pending.into_iter().chain(crate::ui::pending_notices()) {
                        view.toast(text, error, cx);
                    }
                    cx.observe_window_activation(window, |view, window, cx| {
                        match_titlebar(window, cx);
                        let focused = window.is_window_active();
                        if !matches!(
                            WindowManager::get_main_window_state(),
                            WindowState::NotExist | WindowState::Hidden
                        ) {
                            WindowManager::changed(if focused {
                                WindowState::VisibleFocused
                            } else if window.is_visible() {
                                WindowState::VisibleUnfocused
                            } else {
                                WindowState::Minimized
                            });
                        }
                        if focused {
                            lightweight::window_activated();
                        }
                        if !is_preview() {
                            update_hotkeys(focused);
                        }
                        view.focus_changed(focused, cx);
                    })
                    .detach();
                    view
                });
                window.on_window_should_close(cx, |_, _| {
                    WindowManager::hide_main_window();
                    false
                });
                #[cfg(feature = "ui-test")]
                if is_preview() {
                    milestone("view.ready");
                    window.on_next_frame(|_, _| {
                        milestone("frame.ready");
                        if let Ok(root) = dirs::app_home_dir() {
                            let _ = std::fs::write(root.join("ready"), "1");
                        }
                    });
                }
                let _ = tx.send(view.clone());
                cx.new(|cx| {
                    let mut root = Root::new(view, window, cx);
                    crate::ui::apply_fallback_fonts(&mut root);
                    root
                })
            })
            .await;
        let handle = match (handle, graphics) {
            (Err(error), Err(cause)) => return Err(error.context(format!("{cause:#}"))),
            (handle, _) => handle?,
        };
        self.main = Some((handle, rx.await?));
        WindowManager::changed(WindowState::VisibleFocused);
        lightweight::window_activated();
        if !is_preview() {
            cx.update(|cx| cx.activate(true));
        }
        Ok(())
    }

    fn save_geometry(&self, cx: &mut AsyncApp) {
        if let Some((handle, _)) = &self.main
            && let Ok(bounds) = handle.update(cx, |_, window, _| window.window_bounds())
            && let Ok(dir) = dirs::app_home_dir()
        {
            let frame = bounds.get_bounds();
            let geometry = Geometry {
                x: frame.origin.x.into(),
                y: frame.origin.y.into(),
                width: frame.size.width.into(),
                height: frame.size.height.into(),
                maximized: matches!(bounds, WindowBounds::Maximized(_)),
            };
            if let Ok(bytes) = serde_json::to_vec(&geometry) {
                let _ = std::fs::write(dir.join("window.json"), bytes);
            }
        }
    }
}

fn update_hotkeys(focused: bool) {
    AsyncHandler::spawn(move || async move {
        let hotkeys = Hotkey::global();
        if !Config::verge().await.data_arc().enable_global_hotkey.unwrap_or(true) {
            if focused {
                let _ = hotkeys.init(false).await;
            } else {
                let _ = hotkeys.reset();
            }
        }
        #[cfg(target_os = "macos")]
        for key in [
            crate::core::hotkey::SystemHotkey::CmdQ,
            crate::core::hotkey::SystemHotkey::CmdW,
        ] {
            if focused {
                let _ = hotkeys.register_system_hotkey(key).await;
            } else {
                let _ = hotkeys.unregister_system_hotkey(key);
            }
        }
    });
}

fn show(window: &Window, cx: &App) {
    #[cfg(windows)]
    set_visible(window, true);
    cx.activate(true);
    window.activate_window();
}

#[cfg(windows)]
fn hide(window: &Window, _: &App) -> bool {
    set_visible(window, false)
}

#[cfg(target_os = "macos")]
fn hide(_: &Window, cx: &App) -> bool {
    cx.hide();
    true
}

#[cfg(not(any(windows, target_os = "macos")))]
const fn hide(_: &Window, _: &App) -> bool {
    false
}

#[cfg(windows)]
fn set_visible(window: &Window, visible: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, ShowWindow};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    // The borrowed HWND is live for this call, on its owning GPUI thread.
    unsafe {
        let hwnd = handle.hwnd.get() as _;
        let mode = if !visible {
            SW_HIDE
        } else if IsIconic(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(hwnd, mode);
    }
    true
}

/// GPUI's `zoom_window` only ever maximizes on Windows.
#[cfg(windows)]
pub(crate) fn toggle_maximized(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let mode = if window.is_maximized() { SW_RESTORE } else { SW_MAXIMIZE };
    // The borrowed HWND is live for this call. Resizing asynchronously keeps it out of the GPUI
    // update that handles the click.
    unsafe { ShowWindowAsync(handle.hwnd.get() as _, mode) };
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Geometry {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Geometry {
    fn bounds(self, cx: &App) -> Option<WindowBounds> {
        let bounds = gpui::Bounds::new(
            gpui::point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        );
        let title = gpui::point(px(self.x + 50.), px(self.y + 16.));
        if self.width < 520. || self.height < 520. || !cx.displays().iter().any(|d| d.bounds().contains(&title)) {
            return None;
        }
        Some(if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        })
    }
}

fn load_geometry() -> Option<Geometry> {
    serde_json::from_slice(&std::fs::read(dirs::app_home_dir().ok()?.join("window.json")).ok()?).ok()
}

#[cfg(all(windows, test))]
mod tests {
    use super::colorref;

    #[test]
    fn rose_pine_colors_round_trip_to_windows_bgr() {
        for (rgb, bgr) in [(0x1f1d2e, 0x2e1d1f), (0x2a273f, 0x3f272a), (0xfffaf3, 0xf3faff)] {
            assert_eq!(colorref(gpui::rgb(rgb).into()), bgr);
        }
    }
}
