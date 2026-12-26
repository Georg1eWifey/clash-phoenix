use crate::config::{IProfilePreview, IProfiles, IVerge};
use crate::core::lightweight;
use crate::core::notify::{Refresh, announce};
use crate::core::tray::menu_def::TrayAction;
use crate::process::AsyncHandler;
use crate::singleton;
use crate::utils::notification::{NotificationEvent, notify_event};
use crate::utils::window_manager::WindowManager;
use crate::{
    Type,
    config::Config,
    core::lightweight::is_in_lightweight_mode,
    feat, logging,
    utils::{dirs::find_target_icons, help, resolve::is_resolve_done},
};
use phoenix_logging::logging_error;
use phoenix_mihomo::models::Proxies;
use phoenix_mihomo::proxy_view::tray_group_order;
use phoenix_task::scheduled_task::{self, CoalescingJob};
use tokio::fs;
#[cfg(target_os = "linux")]
use tray_icon::menu::Menu;
use tray_icon::menu::MenuEvent;
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::handle;
use crate::core::{manager::RunningMode, runstate::RUN_STATE};
use anyhow::Result;
use parking_lot::Mutex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Once};
use std::time::{Duration, Instant};
use tristr::alias::String;

mod menu;
mod menu_def;
#[cfg(target_os = "macos")]
mod speed_task;
use menu::{Entry, NativeMenu};
use menu_def::{MenuIds, MenuTexts};

const TRAY_CLICK_DEBOUNCE: Duration = Duration::from_millis(300);
pub const TRAY_ID: &str = "clash-phoenix-tray";

static TOOLTIP_VERSION: LazyLock<&'static str> = LazyLock::new(|| {
    let v = env!("CARGO_PKG_VERSION");
    v.split_once('+').map_or_else(
        || v,
        |(main, rest)| Box::leak(format!("{main}+{}", rest.split('.').next().unwrap_or("")).into_boxed_str()),
    )
});

static TRAY_EXISTS: AtomicBool = AtomicBool::new(false);

/// Starts the id of an item that checks the nodes of the group named after it.
const TEST_GROUP_PREFIX: &str = "latency_";

/// Long work started from the menu. Its items stay disabled until it ends.
static UPDATING_PROFILES: AtomicBool = AtomicBool::new(false);
static TESTING_LATENCY: AtomicBool = AtomicBool::new(false);

thread_local! {
    static MAIN_TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    static SHOWN_MENU: RefCell<Option<NativeMenu>> = const { RefCell::new(None) };
}

static MENU_REDRAW: LazyLock<CoalescingJob> = LazyLock::new(|| {
    AsyncHandler::start_driver(scheduled_task::coalescing(
        || async {
            logging_error!(Type::Tray, Tray::global().redraw_menu().await);
        },
        || logging!(error, Type::Tray, "tray menu redraw panicked"),
    ))
});

#[cfg(target_os = "linux")]
mod linux_gtk {
    use anyhow::{Result, anyhow};
    use std::sync::{OnceLock, mpsc};

    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();

    // GTK must create and dispatch every tray object on the thread running
    // its main loop. A failed GTK initialization cannot host a tray.
    fn start() -> Result<(), String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("cvr-tray-gtk".into())
            .spawn(move || {
                if let Err(err) = gtk::init() {
                    let _ = ready_tx.send(Err(format!("GTK initialization failed: {err}")));
                    return;
                }
                gtk::glib::idle_add_once(move || {
                    let _ = ready_tx.send(Ok(()));
                });
                gtk::main();
            })
            .map_err(|err| format!("Failed to start GTK: {err}"))?;
        ready_rx
            .recv()
            .map_err(|err| format!("GTK stopped during startup: {err}"))?
    }

    pub(super) fn dispatch(task: impl FnOnce() + Send + 'static) -> Result<()> {
        STARTED.get_or_init(start).as_ref().map_err(|err| anyhow!("{err}"))?;
        gtk::glib::idle_add_once(task);
        Ok(())
    }
}

fn dispatch_tray_async(task: impl FnOnce() + Send + 'static) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux_gtk::dispatch(task)
    }
    #[cfg(not(target_os = "linux"))]
    {
        crate::desktop::dispatch(task)
    }
}

async fn run_on_tray_thread<T, F>(task: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    dispatch_tray_async(move || {
        let _ = tx.send(task());
    })?;
    rx.await
        .map_err(|_| anyhow::anyhow!("Tray UI thread task was dropped before completing"))?
}

pub(crate) fn has_main_tray() -> bool {
    TRAY_EXISTS.load(Ordering::Acquire)
}

pub(super) fn with_main_tray<R>(f: impl FnOnce(&TrayIcon) -> R) -> Option<R> {
    MAIN_TRAY.with(|cell| cell.borrow().as_ref().map(f))
}

fn ensure_event_handlers() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        TrayIconEvent::set_event_handler(Some(on_tray_icon_event));
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(on_menu_event)));
    });
}

struct DecodedIcon {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

impl DecodedIcon {
    fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let image = image::load_from_memory(bytes)
            .map_err(|err| anyhow::anyhow!("Failed to decode tray icon image: {err}"))?
            .into_rgba8();
        let (width, height) = image.dimensions();
        Ok(Self {
            rgba: image.into_raw(),
            width,
            height,
        })
    }

    fn into_tray_icon(self) -> Result<Icon> {
        Icon::from_rgba(self.rgba, self.width, self.height)
            .map_err(|err| anyhow::anyhow!("Failed to construct tray icon: {err}"))
    }
}

#[derive(Clone, Copy)]
struct TrayMenuOptions<'a> {
    mode: Option<&'a str>,
    system_proxy_enabled: bool,
    tun_mode_enabled: bool,
    is_lightweight_mode: bool,
}

#[derive(Clone)]
struct TrayState {}

enum IconKind {
    Common,
    SysProxy,
    Tun,
}

pub struct Tray {
    last_click: Mutex<Option<Instant>>,
    #[cfg(target_os = "macos")]
    speed_controller: speed_task::TraySpeedController,
}

impl TrayState {
    async fn get_tray_icon(verge: &IVerge) -> Result<DecodedIcon> {
        let tun_mode = verge.enable_tun_mode.unwrap_or(false) && RUN_STATE.state().tun_capable();
        let system_mode = verge.enable_system_proxy.unwrap_or(false);
        let kind = if tun_mode {
            IconKind::Tun
        } else if system_mode {
            IconKind::SysProxy
        } else {
            IconKind::Common
        };
        Self::load_icon(verge, kind).await
    }

    async fn load_icon(verge: &IVerge, kind: IconKind) -> Result<DecodedIcon> {
        let (custom_enabled, icon_name) = match kind {
            IconKind::Common => (verge.common_tray_icon.unwrap_or(false), "common"),
            IconKind::SysProxy => (verge.sysproxy_tray_icon.unwrap_or(false), "sysproxy"),
            IconKind::Tun => (verge.tun_tray_icon.unwrap_or(false), "tun"),
        };

        if custom_enabled
            && let Ok(Some(path)) = find_target_icons(icon_name)
            && let Ok(data) = fs::read(path).await
            && let Ok(icon) = DecodedIcon::from_bytes(&data)
        {
            return Ok(icon);
        }

        use crate::ui::brand::{self, Badge};
        let badge = match kind {
            IconKind::Common => None,
            IconKind::SysProxy => Some(Badge::Proxy),
            IconKind::Tun => Some(Badge::Tun),
        };
        #[cfg(target_os = "macos")]
        let mono = verge.tray_icon.as_deref().is_none_or(|kind| kind == "monochrome");
        #[cfg(not(target_os = "macos"))]
        let mono = false;
        let image = brand::tray(verge, 64, badge, mono)?;
        let (width, height) = image.dimensions();
        Ok(DecodedIcon {
            rgba: image.into_raw(),
            width,
            height,
        })
    }
}

impl Default for Tray {
    fn default() -> Self {
        Self {
            last_click: Mutex::new(None),
            #[cfg(target_os = "macos")]
            speed_controller: speed_task::TraySpeedController::new(),
        }
    }
}

singleton!(Tray, TRAY);

/// A click too soon after the last admitted one is ignored and does not extend the wait.
fn admit_click(last: &mut Option<Instant>, now: Instant) -> bool {
    let admitted = last.is_none_or(|last| now.duration_since(last) >= TRAY_CLICK_DEBOUNCE);
    if admitted {
        *last = Some(now);
    }
    admitted
}

/// Until startup ends it loads, checks and applies the settings, so only items that leave them
/// and the core alone work.
fn menu_item_works(id: &str, startup_done: bool) -> bool {
    startup_done
        || matches!(
            id,
            MenuIds::DASHBOARD
                | MenuIds::COPY_ENV
                | MenuIds::CONF_DIR
                | MenuIds::CORE_DIR
                | MenuIds::LOGS_DIR
                | MenuIds::APP_LOG
                | MenuIds::CORE_LOG
                | MenuIds::RESTART_APP
                | MenuIds::EXIT
        )
}

/// [`menu_item_works`] for a left click on the icon.
const fn click_works(action: TrayAction, startup_done: bool) -> bool {
    startup_done || !matches!(action, TrayAction::SystemProxy | TrayAction::TunMode)
}

impl Tray {
    fn new() -> Self {
        Self::default()
    }

    pub async fn init(&self) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘初始化");
            return Ok(());
        }

        self.create_tray().await?;
        logging!(info, Type::Tray, "System tray created successfully");
        Ok(())
    }

    pub async fn update_click_behavior(&self) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘点击行为更新");
            return Ok(());
        }

        if !has_main_tray() {
            return Err(anyhow::anyhow!("Failed to get main tray"));
        }

        let tray_event = { Config::verge().await.latest_arc().tray_event.clone() };
        let tray_event = TrayAction::from(tray_event.as_deref().unwrap_or("main_window"));
        let show_menu = matches!(tray_event, TrayAction::TrayMenu);

        run_on_tray_thread(move || {
            with_main_tray(|tray| {
                tray.set_show_menu_on_left_click(show_menu);
            })
            .ok_or_else(|| anyhow::anyhow!("Failed to get main tray"))
        })
        .await
    }

    /// Asks for a redraw without waiting for it. Requests made while one runs share the next.
    pub fn request_menu_update(&self) {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘菜单更新");
            return;
        }
        MENU_REDRAW.request();
    }

    /// [`Self::request_menu_update`] for callers that await each tray update.
    pub fn update_menu(&self) -> impl Future<Output = Result<()>> + Send + use<> {
        self.request_menu_update();
        std::future::ready(Ok(()))
    }

    async fn redraw_menu(&self) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            return Ok(());
        }
        if !has_main_tray() {
            logging!(warn, Type::Tray, "Failed to update tray menu: tray not found");
            return Ok(());
        }

        let verge = Config::verge().await;
        // A stopped core has no groups to show, and asking it only delays the rest of the menu.
        let fetch_proxy_groups = !matches!(RUN_STATE.state().mode, RunningMode::NotRunning)
            && verge.latest_arc().tray_proxy_groups_display_mode.as_deref() != Some("disable");

        // TODO: should update tray menu again when it was timeout error
        let (proxy_nodes_data, runtime_proxy_groups_order) = if fetch_proxy_groups {
            let proxy_nodes_data = tokio::time::timeout(Duration::from_millis(1000), async {
                let mut proxies = feat::selectable_proxies().await?;
                feat::latency::add_provider_nodes(&mut proxies).await;
                phoenix_mihomo::Result::Ok(proxies)
            })
            .await
            .map_or(None, |res| res.ok());

            let runtime = Config::runtime().await.latest_arc();
            let runtime_proxy_groups_order = runtime.config.as_ref().map(tray_group_order);

            (proxy_nodes_data, runtime_proxy_groups_order)
        } else {
            (None, None)
        };

        let clash = Config::clash().await.latest_arc();
        let profiles = Config::profiles().await.latest_arc();
        let verge = verge.latest_arc();
        let entries = tray_menu_entries(
            TrayMenuOptions {
                mode: Some(clash.0.get("mode").and_then(|mode| mode.as_str()).unwrap_or("rule")),
                system_proxy_enabled: verge.enable_system_proxy.unwrap_or(false),
                tun_mode_enabled: verge.enable_tun_mode.unwrap_or(false),
                is_lightweight_mode: is_in_lightweight_mode(),
            },
            &verge,
            &profiles,
            runtime_proxy_groups_order,
            proxy_nodes_data,
        );
        run_on_tray_thread(move || show_menu(entries)).await?;

        logging!(debug, Type::Tray, "托盘菜单更新成功");
        Ok(())
    }

    pub async fn update_icon(&self, verge: &IVerge) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘图标更新");
            return Ok(());
        }

        if !has_main_tray() {
            logging!(warn, Type::Tray, "Failed to update tray icon: tray not found");
            return Ok(());
        }

        let decoded_icon = TrayState::get_tray_icon(verge).await?;

        #[cfg(target_os = "macos")]
        let is_monochrome = verge.tray_icon.as_ref().is_none_or(|v| v == "monochrome");

        run_on_tray_thread(move || {
            let icon = Some(decoded_icon.into_tray_icon()?);
            let Some(result) = with_main_tray(|tray| {
                #[cfg(target_os = "macos")]
                {
                    if is_monochrome {
                        tray.set_icon_templated(icon)
                    } else {
                        tray.set_icon(icon)
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    tray.set_icon(icon)
                }
            }) else {
                logging!(warn, Type::Tray, "Failed to update tray icon: tray not found");
                return Ok(());
            };
            logging_error!(Type::Tray, result);
            Ok(())
        })
        .await
    }

    pub async fn update_tooltip(&self) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘提示更新");
            return Ok(());
        }

        if !has_main_tray() {
            logging!(warn, Type::Tray, "Failed to update tray tooltip: tray not found");
            return Ok(());
        }

        let verge = Config::verge().await.latest_arc();
        let system_proxy = verge.enable_system_proxy.unwrap_or(false);
        let tun_mode = verge.enable_tun_mode.unwrap_or(false) && RUN_STATE.state().tun_capable();

        let switch_str = |flag: bool| {
            if flag { "on" } else { "off" }
        };

        let mut current_profile_name = "None".into();
        {
            let profiles = Config::profiles().await;
            let profiles = profiles.latest_arc();
            if let Some(current_profile_uid) = profiles.current.as_ref()
                && let Ok(profile) = profiles.get_item(current_profile_uid)
            {
                current_profile_name = match &profile.name {
                    Some(profile_name) => profile_name.to_string(),
                    None => current_profile_name,
                };
            }
        }

        let sys_proxy_text = phoenix_i18n::t!("tray.tooltip.systemProxy");
        let tun_text = phoenix_i18n::t!("tray.tooltip.tun");
        let profile_text = phoenix_i18n::t!("tray.tooltip.profile");

        let reassembled_version = *TOOLTIP_VERSION;

        let tooltip = format!(
            "Clash Phoenix {}\n{}: {}\n{}: {}\n{}: {}",
            reassembled_version,
            sys_proxy_text,
            switch_str(system_proxy),
            tun_text,
            switch_str(tun_mode),
            profile_text,
            current_profile_name
        );

        run_on_tray_thread(move || {
            let Some(result) = with_main_tray(|tray| tray.set_tooltip(Some(&tooltip))) else {
                logging!(warn, Type::Tray, "Failed to update tray tooltip: tray not found");
                return Ok(());
            };
            logging_error!(Type::Tray, result);
            Ok(())
        })
        .await
    }

    pub async fn update_part(&self) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘局部更新");
            return Ok(());
        }
        self.request_menu_update();
        self.update_indicators().await
    }

    /// Everything the tray shows without opening its menu.
    pub async fn update_indicators(&self) -> Result<()> {
        let verge = Config::verge().await.data_arc();
        self.update_icon(&verge).await?;
        #[cfg(target_os = "macos")]
        self.update_speed_task(verge.enable_tray_speed.unwrap_or(false));
        self.update_tooltip().await?;
        Ok(())
    }

    pub async fn update_menu_and_icon(&self) {
        self.request_menu_update();
        let verge = Config::verge().await.data_arc();
        logging_error!(Type::Tray, self.update_icon(&verge).await);
    }

    async fn create_tray(&self) -> Result<()> {
        if handle::Handle::global().is_exiting() {
            logging!(debug, Type::Tray, "应用正在退出，跳过托盘创建");
            return Ok(());
        }

        logging!(info, Type::Tray, "正在创建系统托盘");

        let verge = Config::verge().await.data_arc();

        let decoded_icon = TrayState::get_tray_icon(&verge).await?;

        #[cfg(target_os = "macos")]
        let is_monochrome = verge.tray_icon.as_ref().is_none_or(|v| v == "monochrome");
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let show_menu_on_left_click = verge.tray_event.as_ref().is_some_and(|v| v == "tray_menu");

        ensure_event_handlers();

        run_on_tray_thread(move || {
            MAIN_TRAY.with(|cell| {
                let _ = cell.borrow_mut().take();
            });
            SHOWN_MENU.take();
            TRAY_EXISTS.store(false, Ordering::Release);

            let icon = decoded_icon.into_tray_icon()?;
            let builder = TrayIconBuilder::new().with_id(TRAY_ID);

            #[cfg(target_os = "macos")]
            let builder = if is_monochrome {
                builder.with_icon_templated(icon)
            } else {
                builder.with_icon(icon)
            };
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_icon(icon);

            #[cfg(any(target_os = "macos", target_os = "windows"))]
            let builder = builder.with_menu_on_left_click(show_menu_on_left_click);

            #[cfg(target_os = "linux")]
            let builder = builder.with_menu(Box::new(Menu::new()));

            let tray = builder
                .build()
                .map_err(|err| anyhow::anyhow!("Failed to build system tray icon: {err}"))?;

            MAIN_TRAY.with(|cell| {
                *cell.borrow_mut() = Some(tray);
            });
            TRAY_EXISTS.store(true, Ordering::Release);
            Ok(())
        })
        .await
    }

    fn should_handle_tray_click(&self) -> bool {
        let allow = admit_click(&mut self.last_click.lock(), Instant::now());
        if !allow {
            logging!(debug, Type::Tray, "tray click rate limited");
        }
        allow
    }

    #[cfg(target_os = "macos")]
    pub fn update_speed_task(&self, enable_tray_speed: bool) {
        self.speed_controller.update_task(enable_tray_speed);
    }
}

fn create_hotkeys(hotkeys: &Option<Vec<String>>) -> HashMap<&str, &str> {
    hotkeys.as_ref().map_or_default(|h| {
        h.iter()
            .filter_map(|item| {
                let mut parts = item.split(',');
                match (parts.next(), parts.next()) {
                    (Some(func), Some(key)) => {
                        // 托盘菜单的 `accelerator` 在 Linux/Windows 下不支持小键盘按键，Windows 下也不支持 Win 键（前端上报为 `CMD`）
                        let uppercase_key = key.to_uppercase();
                        let unsupported =
                            uppercase_key.contains("NUMPAD") || (cfg!(windows) && uppercase_key.contains("CMD"));
                        if unsupported { None } else { Some((func, key)) }
                    }
                    _ => None,
                }
            })
            .collect::<HashMap<&str, &str>>()
    })
}

fn profile_entries(profiles_preview: Vec<IProfilePreview<'_>>) -> Vec<Entry> {
    profiles_preview
        .into_iter()
        .map(|profile| {
            Entry::check(
                format!("profiles_{}", profile.uid),
                profile.name.as_str(),
                profile.is_current,
            )
        })
        .collect()
}

fn proxy_group_entries(
    proxy_mode: &str,
    proxy_group_order_map: Option<HashMap<String, usize>>,
    proxy_nodes_data: Option<Proxies>,
    test_text: &str,
) -> Vec<Entry> {
    let mut submenus: Vec<(String, usize, Entry)> = Vec::new();
    let test_idle = !TESTING_LATENCY.load(Ordering::Acquire);

    // TODO: 应用启动时，内核还未启动完全，无法获取代理节点信息
    if let Some(proxy_nodes_data) = proxy_nodes_data {
        for (group_name, group_data) in proxy_nodes_data.proxies.iter() {
            let should_show = match proxy_mode {
                "global" => group_name == "GLOBAL",
                _ => group_name != "GLOBAL",
            } && !group_data.hidden.unwrap_or_default();

            if !should_show {
                continue;
            }

            let Some(all_proxies) = group_data.all.as_ref().filter(|nodes| !nodes.is_empty()) else {
                continue;
            };

            let now_proxy = group_data.now.as_deref().unwrap_or_default();

            let nodes = all_proxies.iter().map(|proxy_str| {
                let delay_text = proxy_nodes_data
                    .proxies
                    .get(proxy_str)
                    .and_then(|h| h.history.last())
                    .map_or_else(
                        || "-ms".into(),
                        |h| match h.delay {
                            0 => "-ms".into(),
                            delay if delay >= 10000 => "-ms".into(),
                            _ => format!("{}ms", h.delay),
                        },
                    );
                Entry::check(
                    format!("proxy_{group_name}_{proxy_str}"),
                    format!("{proxy_str}   | {delay_text}"),
                    *proxy_str == now_proxy,
                )
            });
            let children = [
                Entry::item(format!("{TEST_GROUP_PREFIX}{group_name}"), test_text).enabled(test_idle),
                Entry::separator(),
            ]
            .into_iter()
            .chain(nodes)
            .collect();

            let insertion_index = submenus.len();
            submenus.push((
                group_name.into(),
                insertion_index,
                Entry::submenu(format!("proxy_group_{group_name}"), group_name, children),
            ));
        }
    }

    if let Some(order_map) = proxy_group_order_map.as_ref() {
        submenus.sort_by(|(name_a, original_index_a, _), (name_b, original_index_b, _)| {
            match (order_map.get(name_a), order_map.get(name_b)) {
                (Some(index_a), Some(index_b)) => index_a.cmp(index_b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => original_index_a.cmp(original_index_b),
            }
        });
    }

    submenus.into_iter().map(|(_, _, submenu)| submenu).collect()
}

/// Lays the groups out in the top menu, or inside one submenu.
fn proxies_entries(inline: bool, groups: Vec<Entry>, texts: &MenuTexts) -> Vec<Entry> {
    if groups.is_empty() {
        return Vec::new();
    }
    let test_all = Entry::item(MenuIds::TEST_LATENCY, texts.test_latency.as_ref())
        .enabled(!TESTING_LATENCY.load(Ordering::Acquire));
    if inline {
        groups.into_iter().chain([test_all]).collect()
    } else {
        let children = [test_all, Entry::separator()].into_iter().chain(groups).collect();
        vec![Entry::submenu(MenuIds::PROXIES, texts.proxies.as_ref(), children)]
    }
}

fn tray_menu_entries(
    options: TrayMenuOptions<'_>,
    verge_settings: &IVerge,
    profiles_config: &IProfiles,
    proxy_group_order_map: Option<HashMap<String, usize>>,
    proxy_nodes_data: Option<Proxies>,
) -> Vec<Entry> {
    let current_proxy_mode = options.mode.unwrap_or("");
    let tun_mode_available = RUN_STATE.state().tun_capable();
    let version = env!("CARGO_PKG_VERSION");
    let hotkeys = create_hotkeys(&verge_settings.hotkeys);
    let hotkey = |action: &str| hotkeys.get(action).copied();
    let texts = MenuTexts::new();
    let item = |id: &str, text: &str| Entry::item(id, text);

    let mut entries = vec![
        item(MenuIds::DASHBOARD, &texts.dashboard).accelerator(hotkey("open_or_close_dashboard")),
        Entry::separator(),
    ];

    let modes = [
        (MenuIds::RULE_MODE, &texts.rule_mode, "rule", "clash_mode_rule"),
        (MenuIds::GLOBAL_MODE, &texts.global_mode, "global", "clash_mode_global"),
        (MenuIds::DIRECT_MODE, &texts.direct_mode, "direct", "clash_mode_direct"),
    ]
    .map(|(id, text, mode, action)| {
        Entry::check(id, text.as_ref(), current_proxy_mode == mode).accelerator(hotkey(action))
    });
    if verge_settings.tray_inline_outbound_modes.unwrap_or(false) {
        entries.extend(modes);
    } else {
        let current_mode_text = match current_proxy_mode {
            "global" => phoenix_i18n::t!("tray.global"),
            "direct" => phoenix_i18n::t!("tray.direct"),
            _ => phoenix_i18n::t!("tray.rule"),
        };
        entries.push(Entry::submenu(
            MenuIds::OUTBOUND_MODES,
            format!("{} ({})", texts.outbound_modes, current_mode_text),
            modes.into(),
        ));
    }

    let can_update_profiles =
        !UPDATING_PROFILES.load(Ordering::Acquire) && !remote_profiles(profiles_config).is_empty();
    entries.extend([
        Entry::separator(),
        Entry::submenu(
            MenuIds::PROFILES,
            texts.profiles.as_ref(),
            profile_entries(profiles_config.profiles_preview().unwrap_or_default()),
        ),
        item(MenuIds::UPDATE_PROFILES, &texts.update_profiles).enabled(can_update_profiles),
    ]);

    let display_mode = verge_settings
        .tray_proxy_groups_display_mode
        .as_deref()
        .unwrap_or("default");
    if matches!(display_mode, "default" | "inline") {
        let groups = proxy_group_entries(
            current_proxy_mode,
            proxy_group_order_map,
            proxy_nodes_data,
            &texts.test_latency,
        );
        entries.extend(proxies_entries(display_mode == "inline", groups, &texts));
    }

    let open_dir = vec![
        item(MenuIds::CONF_DIR, &texts.conf_dir),
        item(MenuIds::CORE_DIR, &texts.core_dir),
        item(MenuIds::LOGS_DIR, &texts.logs_dir),
        item(MenuIds::APP_LOG, &texts.app_log),
        item(MenuIds::CORE_LOG, &texts.core_log),
    ];
    let more = vec![
        item(MenuIds::COPY_ENV, &texts.copy_env),
        item(MenuIds::CLOSE_ALL_CONNECTIONS, &texts.close_all_connections),
        item(MenuIds::RESTART_CLASH, &texts.restart_clash),
        item(MenuIds::RESTART_APP, &texts.restart_app),
        item(MenuIds::VERGE_VERSION, &format!("{} {version}", texts.verge_version)),
    ];
    let quit_accelerator = hotkey("quit");
    #[cfg(target_os = "macos")]
    let quit_accelerator = quit_accelerator.or(Some("Cmd+Q"));

    entries.extend([
        Entry::separator(),
        Entry::check(
            MenuIds::SYSTEM_PROXY,
            texts.system_proxy.as_ref(),
            options.system_proxy_enabled,
        )
        .accelerator(hotkey("toggle_system_proxy")),
        Entry::check(MenuIds::TUN_MODE, texts.tun_mode.as_ref(), options.tun_mode_enabled)
            .enabled(tun_mode_available)
            .accelerator(hotkey("toggle_tun_mode")),
        Entry::separator(),
        Entry::check(
            MenuIds::LIGHTWEIGHT_MODE,
            texts.lightweight_mode.as_ref(),
            options.is_lightweight_mode,
        )
        .accelerator(hotkey("entry_lightweight_mode")),
        Entry::submenu(MenuIds::OPEN_DIR, texts.open_dir.as_ref(), open_dir),
        Entry::submenu(MenuIds::MORE, texts.more.as_ref(), more),
        Entry::separator(),
        item(MenuIds::EXIT, &texts.exit).accelerator(quit_accelerator),
    ]);
    entries
}

/// Runs on the tray thread. Native items are only replaced when the layout changed.
fn show_menu(entries: Vec<Entry>) -> Result<()> {
    SHOWN_MENU.with_borrow_mut(|shown| {
        let updated = match shown {
            Some(shown) => shown.update(entries),
            None => Err(entries),
        };
        let Err(entries) = updated else {
            return Ok(());
        };
        let (menu, native) = NativeMenu::build(entries)?;
        if with_main_tray(|tray| tray.set_menu(Some(Box::new(menu)))).is_none() {
            logging!(warn, Type::Tray, "Failed to update tray menu: tray not found");
            return Ok(());
        }
        *shown = Some(native);
        Ok(())
    })
}

fn remote_profiles(profiles: &IProfiles) -> Vec<std::string::String> {
    profiles
        .items
        .iter()
        .flatten()
        .filter(|item| item.itype.as_deref() == Some("remote"))
        .filter_map(|item| item.uid.as_ref().map(ToString::to_string))
        .collect()
}

/// Runs `work` unless it is already running, and redraws the menu when it starts and ends.
async fn run_from_menu(busy: &AtomicBool, work: impl Future<Output = NotificationEvent<'static>>) {
    if busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let running = std::mem::DropGuard::new((), |()| busy.store(false, Ordering::Release));
    Tray::global().request_menu_update();
    let event = work.await;
    drop(running);
    Tray::global().request_menu_update();
    notify_event(event).await;
}

async fn update_profiles() {
    run_from_menu(&UPDATING_PROFILES, async {
        let uids = remote_profiles(&Config::profiles().await.latest_arc());
        let total = uids.len();
        let failed = feat::refresh_profiles(uids).await.len();
        announce(Refresh::Profiles);
        NotificationEvent::ProfilesUpdated {
            updated: total - failed,
            failed,
        }
    })
    .await;
}

async fn test_latency(group: Option<&str>) {
    run_from_menu(&TESTING_LATENCY, async {
        match feat::latency::check_groups(group).await {
            Ok((reachable, tested)) => {
                announce(Refresh::Proxies);
                NotificationEvent::LatencyTested { reachable, tested }
            }
            Err(error) => {
                logging!(error, Type::Tray, "Failed to check latency from the tray: {error:#}");
                NotificationEvent::LatencyTestFailed
            }
        }
    })
    .await;
}

fn on_tray_icon_event(tray_event: TrayIconEvent) {
    if matches!(
        tray_event,
        TrayIconEvent::Move { .. } | TrayIconEvent::Leave { .. } | TrayIconEvent::Enter { .. }
    ) {
        return;
    }

    const CLICK_STATE: MouseButtonState = if cfg!(target_os = "linux") {
        MouseButtonState::Up
    } else {
        MouseButtonState::Down
    };
    if let TrayIconEvent::Click {
        id,
        button: MouseButton::Left,
        button_state: CLICK_STATE,
        ..
    } = tray_event
    {
        if id.as_ref() != TRAY_ID {
            return;
        }
        if !Tray::global().should_handle_tray_click() {
            return;
        }

        AsyncHandler::spawn(|| async move {
            let configured_event = if cfg!(target_os = "linux") {
                None
            } else {
                Config::verge().await.data_arc().tray_event.clone()
            };
            let verge_tray_event = configured_event.as_deref().unwrap_or("main_window");
            let verge_tray_action = TrayAction::from(verge_tray_event);
            logging!(debug, Type::Tray, "tray event: {verge_tray_action:?}");
            if !click_works(verge_tray_action, is_resolve_done()) {
                logging!(info, Type::Tray, "Tray click ignored until startup has finished");
                return;
            }
            match verge_tray_action {
                TrayAction::SystemProxy => {
                    let _ = feat::toggle_system_proxy().await;
                }
                TrayAction::TunMode => {
                    let _ = feat::toggle_tun_mode(None).await;
                }
                TrayAction::MainWindow => {
                    if !lightweight::exit_lightweight_mode().await {
                        WindowManager::show_main_window().await;
                    };
                }
                // tray_menu 模式下菜单由系统原生展示（见 set_show_menu_on_left_click），
                // 左键点击事件无需额外处理
                TrayAction::TrayMenu => {}
                TrayAction::Unknown => {
                    logging!(warn, Type::Tray, "invalid tray event: {}", verge_tray_event);
                }
            };
        });
    }
}

fn on_menu_event(event: MenuEvent) {
    let clicked = event.id.clone();
    logging_error!(
        Type::Tray,
        dispatch_tray_async(move || {
            SHOWN_MENU.with_borrow(|shown| {
                if let Some(shown) = shown {
                    shown.undo_native_toggle(&clicked);
                }
            });
        })
    );
    if !menu_item_works(event.id.as_ref(), is_resolve_done()) {
        logging!(
            info,
            Type::Tray,
            "Tray menu item {:?} ignored until startup has finished",
            event.id
        );
        return;
    }
    if !Tray::global().should_handle_tray_click() {
        return;
    }
    if event.id.as_ref().is_empty() {
        return;
    }
    AsyncHandler::spawn(move || async move {
        match event.id.as_ref() {
            mode @ (MenuIds::RULE_MODE | MenuIds::GLOBAL_MODE | MenuIds::DIRECT_MODE) => {
                if let Some(final_mode) = mode.strip_circumfix("tray_", "_mode") {
                    logging!(info, Type::ProxyMode, "Switch Proxy Mode To: {}", final_mode);
                    let _ = feat::change_clash_mode(final_mode.into()).await;
                }
            }
            MenuIds::DASHBOARD => {
                logging!(info, Type::Tray, "托盘菜单点击: 打开窗口");
                if !lightweight::exit_lightweight_mode().await {
                    WindowManager::show_main_window().await;
                };
            }
            MenuIds::SYSTEM_PROXY => {
                let _ = feat::toggle_system_proxy().await;
            }
            MenuIds::TUN_MODE => {
                feat::toggle_tun_mode(None).await;
            }
            MenuIds::CLOSE_ALL_CONNECTIONS => {
                if let Err(err) = handle::Handle::mihomo().close_all_connections().await {
                    logging!(error, Type::Tray, "Failed to close all connections from tray: {err}");
                }
            }
            MenuIds::COPY_ENV => {
                if let Err(err) = feat::copy_clash_env().await {
                    logging!(
                        error,
                        Type::Tray,
                        "Failed to copy proxy environment variables from tray: {err:#}"
                    );
                }
            }
            MenuIds::CONF_DIR => {
                let _ = feat::open_app_dir();
            }
            MenuIds::CORE_DIR => {
                let _ = feat::open_core_dir().await;
            }
            MenuIds::LOGS_DIR => {
                let _ = feat::open_logs_dir();
            }
            MenuIds::APP_LOG => {
                let _ = help::open_app_latest_log();
            }
            MenuIds::CORE_LOG => {
                let _ = help::open_core_latest_log().await;
            }
            MenuIds::RESTART_CLASH => feat::restart_clash_core().await,
            MenuIds::RESTART_APP => feat::restart_app().await,
            MenuIds::LIGHTWEIGHT_MODE => {
                if !is_in_lightweight_mode() {
                    lightweight::entry_lightweight_mode().await;
                } else {
                    lightweight::exit_lightweight_mode().await;
                }
            }
            MenuIds::EXIT => {
                feat::quit().await;
            }
            MenuIds::UPDATE_PROFILES => update_profiles().await,
            MenuIds::TEST_LATENCY => test_latency(None).await,
            id if let Some(group) = id.strip_prefix(TEST_GROUP_PREFIX) => test_latency(Some(group)).await,
            id if id.starts_with("profiles_") => {
                let profile_index = match id.strip_prefix("profiles_") {
                    Some(index_str) => index_str,
                    None => return,
                };
                feat::toggle_proxy_profile(profile_index.into()).await;
            }
            id if id.starts_with("proxy_") => {
                let rest = match id.strip_prefix("proxy_") {
                    Some(r) => r,
                    None => return,
                };
                let (group_name, proxy_name) = match rest.split_once('_') {
                    Some((g, p)) => (g, p),
                    None => return,
                };
                if let Err(err) = feat::switch_proxy_node(group_name, proxy_name, false).await {
                    logging!(error, Type::Tray, "Failed to switch proxy: {err:#}");
                }
            }
            _ => {
                logging!(debug, Type::Tray, "Unhandled tray menu event: {:?}", event.id);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_are_admitted_once_per_period() {
        let start = Instant::now();
        let mut last = None;
        let mut click = |after_ms| admit_click(&mut last, start + Duration::from_millis(after_ms));
        assert!(click(0));
        assert!(!click(200));
        assert!(!click(299));
        assert!(click(300));
        assert!(!click(599));
    }

    #[test]
    fn commands_that_change_settings_wait_for_startup() {
        let changing = [
            MenuIds::RULE_MODE,
            MenuIds::GLOBAL_MODE,
            MenuIds::DIRECT_MODE,
            MenuIds::SYSTEM_PROXY,
            MenuIds::TUN_MODE,
            MenuIds::RESTART_CLASH,
            MenuIds::LIGHTWEIGHT_MODE,
            MenuIds::UPDATE_PROFILES,
            MenuIds::TEST_LATENCY,
            "profiles_uid",
            "proxy_group_node",
        ];
        for id in changing {
            assert!(!menu_item_works(id, false), "{id}");
            assert!(menu_item_works(id, true), "{id}");
        }
        for id in [MenuIds::DASHBOARD, MenuIds::RESTART_APP, MenuIds::EXIT] {
            assert!(menu_item_works(id, false), "{id}");
        }

        for action in [TrayAction::SystemProxy, TrayAction::TunMode] {
            assert!(!click_works(action, false), "{action:?}");
            assert!(click_works(action, true), "{action:?}");
        }
        assert!(click_works(TrayAction::MainWindow, false));
    }
}
