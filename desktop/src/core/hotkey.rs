use crate::core::notify::NoticeStatus;
use crate::process::AsyncHandler;
use crate::singleton;
use crate::utils::notification::{NotificationEvent, notify_event as notify_always};
use crate::utils::window_manager::{WindowManager, WindowState};
use crate::{
    config::Config,
    core::{CoreManager, handle, lightweight::entry_lightweight_mode},
    feat,
};
use anyhow::{Result, bail};
use arc_swap::ArcSwap;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey},
};
use parking_lot::RwLock;
use phoenix_logging::{Type, logging};
use std::{
    cell::RefCell,
    collections::HashMap,
    fmt,
    str::FromStr,
    sync::{
        Arc, Once,
        atomic::{AtomicBool, Ordering},
    },
};
use tristr::alias::String;

/// Tells the user what a hotkey just did, unless they turned that off.
async fn notify_event(event: NotificationEvent<'_>) {
    if Config::verge()
        .await
        .data_arc()
        .enable_hotkey_notification
        .unwrap_or(true)
    {
        notify_always(event).await;
    }
}

thread_local! {
    static HOTKEY_MANAGER: RefCell<Option<GlobalHotKeyManager>> = const { RefCell::new(None) };
}

fn with_hotkey_manager<T>(f: impl FnOnce(&GlobalHotKeyManager) -> Result<T>) -> Result<T> {
    HOTKEY_MANAGER.with(|cell| {
        let mut manager = cell.borrow_mut();
        if manager.is_none() {
            let created = GlobalHotKeyManager::new()
                .map_err(|err| anyhow::anyhow!("Failed to initialize global hotkey manager: {err}"))?;
            *manager = Some(created);
        }
        let Some(manager) = manager.as_ref() else {
            bail!("Global hotkey manager unavailable");
        };
        f(manager)
    })
}

fn ensure_event_handler() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        GlobalHotKeyEvent::set_event_handler(Some(on_global_hotkey_event));
    });
}

fn parse_hotkey(hotkey: &str) -> Result<HotKey> {
    HotKey::from_str(hotkey.trim()).map_err(|err| anyhow::anyhow!("Invalid hotkey `{hotkey}`: {err}"))
}

struct RegisteredHotkey {
    hotkey: HotKey,
    function: HotkeyFunction,
    pressed: AtomicBool,
}

fn on_global_hotkey_event(event: GlobalHotKeyEvent) {
    let entry = Hotkey::global().registered.read().get(&event.id).map(Arc::clone);
    let Some(entry) = entry else {
        return;
    };

    match event.state {
        HotKeyState::Released => {
            entry.pressed.store(false, Ordering::Relaxed);
        }
        HotKeyState::Pressed => {
            if entry.pressed.swap(true, Ordering::Relaxed) {
                logging!(
                    debug,
                    Type::Hotkey,
                    "Ignoring repeated hotkey press: {:?}",
                    entry.hotkey
                );
                return;
            }

            logging!(debug, Type::Hotkey, "Hotkey pressed: {:?}", entry.hotkey);
            let function = entry.function;
            let key = entry.hotkey.key;
            let is_quit = matches!(function, HotkeyFunction::Quit);

            if key == Code::KeyQ && is_quit {
                if WindowManager::get_main_window_state() == WindowState::VisibleFocused {
                    logging!(debug, Type::Hotkey, "Executing quit function");
                    Hotkey::execute_function(function);
                }
            } else {
                AsyncHandler::spawn(move || async move {
                    logging!(debug, Type::Hotkey, "Executing function directly");

                    let is_enable_global_hotkey = Config::verge().await.data_arc().enable_global_hotkey.unwrap_or(true);

                    if is_enable_global_hotkey || WindowManager::get_main_window_state() == WindowState::VisibleFocused
                    {
                        Hotkey::execute_function(function);
                    }
                });
            }
        }
    }
}

/// Enum representing all available hotkey functions
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyFunction {
    OpenOrCloseDashboard,
    ClashModeRule,
    ClashModeGlobal,
    ClashModeDirect,
    ToggleSystemProxy,
    ToggleTunMode,
    EntryLightweightMode,
    ReactivateProfiles,
    Quit,
    #[cfg(target_os = "macos")]
    Hide,
}

impl fmt::Display for HotkeyFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::OpenOrCloseDashboard => "open_or_close_dashboard",
            Self::ClashModeRule => "clash_mode_rule",
            Self::ClashModeGlobal => "clash_mode_global",
            Self::ClashModeDirect => "clash_mode_direct",
            Self::ToggleSystemProxy => "toggle_system_proxy",
            Self::ToggleTunMode => "toggle_tun_mode",
            Self::EntryLightweightMode => "entry_lightweight_mode",
            Self::ReactivateProfiles => "reactivate_profiles",
            Self::Quit => "quit",
            #[cfg(target_os = "macos")]
            Self::Hide => "hide",
        };
        write!(f, "{s}")
    }
}

impl FromStr for HotkeyFunction {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "open_or_close_dashboard" => Ok(Self::OpenOrCloseDashboard),
            "clash_mode_rule" => Ok(Self::ClashModeRule),
            "clash_mode_global" => Ok(Self::ClashModeGlobal),
            "clash_mode_direct" => Ok(Self::ClashModeDirect),
            "toggle_system_proxy" => Ok(Self::ToggleSystemProxy),
            "toggle_tun_mode" => Ok(Self::ToggleTunMode),
            "entry_lightweight_mode" => Ok(Self::EntryLightweightMode),
            "reactivate_profiles" => Ok(Self::ReactivateProfiles),
            "quit" => Ok(Self::Quit),
            #[cfg(target_os = "macos")]
            "hide" => Ok(Self::Hide),
            _ => bail!("invalid hotkey function: {}", s),
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Enum representing predefined system hotkeys
pub enum SystemHotkey {
    CmdQ,
    CmdW,
}

#[cfg(target_os = "macos")]
impl fmt::Display for SystemHotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::CmdQ => "CMD+Q",
            Self::CmdW => "CMD+W",
        };
        write!(f, "{s}")
    }
}

#[cfg(target_os = "macos")]
impl SystemHotkey {
    pub const fn function(self) -> HotkeyFunction {
        match self {
            Self::CmdQ => HotkeyFunction::Quit,
            Self::CmdW => HotkeyFunction::Hide,
        }
    }
}

pub struct Hotkey {
    current: ArcSwap<Vec<String>>,
    registered: RwLock<HashMap<u32, Arc<RegisteredHotkey>>>,
}

impl Hotkey {
    fn new() -> Self {
        Self {
            current: ArcSwap::new(Arc::new(Vec::new())),
            registered: RwLock::new(HashMap::new()),
        }
    }

    /// Execute the function associated with a hotkey function enum
    fn execute_function(function: HotkeyFunction) {
        match function {
            HotkeyFunction::OpenOrCloseDashboard => {
                AsyncHandler::spawn(async move || {
                    crate::feat::open_or_close_dashboard().await;
                    notify_event(NotificationEvent::DashboardToggled).await;
                });
            }
            HotkeyFunction::ClashModeRule => {
                AsyncHandler::spawn(async move || {
                    // 错误已在 change_clash_mode 内部记录，此处显式忽略返回值
                    let _ = feat::change_clash_mode("rule".into()).await;
                    notify_event(NotificationEvent::ClashModeChanged { mode: "Rule" }).await;
                });
            }
            HotkeyFunction::ClashModeGlobal => {
                AsyncHandler::spawn(async move || {
                    // 错误已在 change_clash_mode 内部记录，此处显式忽略返回值
                    let _ = feat::change_clash_mode("global".into()).await;
                    notify_event(NotificationEvent::ClashModeChanged { mode: "Global" }).await;
                });
            }
            HotkeyFunction::ClashModeDirect => {
                AsyncHandler::spawn(async move || {
                    // 错误已在 change_clash_mode 内部记录，此处显式忽略返回值
                    let _ = feat::change_clash_mode("direct".into()).await;
                    notify_event(NotificationEvent::ClashModeChanged { mode: "Direct" }).await;
                });
            }
            HotkeyFunction::ToggleSystemProxy => {
                AsyncHandler::spawn(async move || {
                    if let Some(is_proxy_enabled) = feat::toggle_system_proxy().await {
                        notify_event(NotificationEvent::SystemProxyToggled(is_proxy_enabled)).await;
                    }
                });
            }
            HotkeyFunction::ToggleTunMode => {
                AsyncHandler::spawn(async move || {
                    let is_tun_enable = feat::toggle_tun_mode(None).await;
                    notify_event(NotificationEvent::TunModeToggled(is_tun_enable)).await;
                });
            }
            HotkeyFunction::EntryLightweightMode => {
                AsyncHandler::spawn(async move || {
                    entry_lightweight_mode().await;
                    notify_event(NotificationEvent::LightweightModeEntered).await;
                });
            }
            HotkeyFunction::ReactivateProfiles => {
                AsyncHandler::spawn(async move || match CoreManager::global().update_config_forced().await {
                    Ok(outcome) if outcome.is_valid() => {
                        handle::Handle::refresh_clash();
                        notify_event(NotificationEvent::ProfilesReactivated).await;
                    }
                    Ok(outcome) => {
                        let message = outcome.to_string();
                        logging!(
                            warn,
                            Type::Hotkey,
                            "Hotkey profile reactivation failed validation: {}",
                            message.as_str()
                        );
                        handle::Handle::notice(NoticeStatus::ReactivateProfilesError, message);
                    }
                    Err(err) => {
                        logging!(
                            error,
                            Type::Hotkey,
                            "Failed to reactivate subscriptions via hotkey: {}",
                            err
                        );
                        handle::Handle::notice(NoticeStatus::ReactivateProfilesError, err.to_string());
                    }
                });
            }
            HotkeyFunction::Quit => {
                AsyncHandler::spawn(async move || {
                    notify_event(NotificationEvent::AppQuit).await;
                    feat::quit().await;
                });
            }
            #[cfg(target_os = "macos")]
            HotkeyFunction::Hide => {
                AsyncHandler::spawn(async move || {
                    feat::hide().await;
                });
            }
        }
    }

    #[cfg(target_os = "macos")]
    /// Register a system hotkey using enum
    pub async fn register_system_hotkey(&self, hotkey: SystemHotkey) -> Result<()> {
        let hotkey_str = hotkey.to_string();
        let function = hotkey.function();
        self.register_hotkey_with_function(&hotkey_str, function).await
    }

    #[cfg(target_os = "macos")]
    /// Unregister a system hotkey using enum
    pub fn unregister_system_hotkey(&self, hotkey: SystemHotkey) -> Result<()> {
        let hotkey_str = hotkey.to_string();
        self.unregister(&hotkey_str)
    }

    /// Register a hotkey with function enum
    pub async fn register_hotkey_with_function(&self, hotkey: &str, function: HotkeyFunction) -> Result<()> {
        logging!(
            debug,
            Type::Hotkey,
            "Attempting to register hotkey: {} for function: {}",
            hotkey,
            function
        );

        let parsed = parse_hotkey(hotkey)?;
        let id = parsed.id();
        ensure_event_handler();

        let was_registered = self.registered.write().remove(&id).is_some();
        let hotkey_owned = hotkey.to_owned();

        let (tx, rx) = tokio::sync::oneshot::channel();
        crate::desktop::dispatch(move || {
            let result = with_hotkey_manager(|manager| {
                if was_registered {
                    logging!(
                        debug,
                        Type::Hotkey,
                        "Hotkey {} was already registered, unregistering first",
                        hotkey_owned
                    );
                    let _ = manager.unregister(parsed);
                }
                manager
                    .register(parsed)
                    .map_err(|err| anyhow::anyhow!("Failed to register hotkey `{hotkey_owned}`: {err}"))
            });
            if result.is_ok() {
                Self::global().registered.write().insert(
                    id,
                    Arc::new(RegisteredHotkey {
                        hotkey: parsed,
                        function,
                        pressed: AtomicBool::new(false),
                    }),
                );
            }
            let _ = tx.send(result);
        })?;

        rx.await
            .map_err(|_| anyhow::anyhow!("Hotkey registration task was dropped before completing"))??;

        logging!(
            debug,
            Type::Hotkey,
            "Successfully registered hotkey {} for {}",
            hotkey,
            function
        );
        Ok(())
    }
}

singleton!(Hotkey, INSTANCE);

impl Hotkey {
    pub async fn init(&self, skip: bool) -> Result<()> {
        if skip {
            logging!(debug, Type::Hotkey, "skip register all hotkeys");
            return Ok(());
        }
        let verge = Config::verge().await;
        let enable_global_hotkey = verge.latest_arc().enable_global_hotkey.unwrap_or(true);

        logging!(
            debug,
            Type::Hotkey,
            "Initializing global hotkeys: {}",
            enable_global_hotkey
        );

        // Extract hotkeys data before async operations
        let hotkeys = verge.latest_arc().hotkeys.clone();

        if let Some(hotkeys) = hotkeys {
            logging!(debug, Type::Hotkey, "Has {} hotkeys need to register", hotkeys.len());

            for hotkey in hotkeys.iter() {
                let mut iter = hotkey.split(',');
                let func = iter.next();
                let key = iter.next();

                match (key, func) {
                    (Some(key), Some(func)) => {
                        logging!(debug, Type::Hotkey, "Registering hotkey: {} -> {}", key, func);
                        if let Err(e) = self.register(key, func).await {
                            logging!(
                                error,
                                Type::Hotkey,
                                "Failed to register hotkey {} -> {}: {:?}",
                                key,
                                func,
                                e
                            );
                        } else {
                            logging!(
                                debug,
                                Type::Hotkey,
                                "Successfully registered hotkey {} -> {}",
                                key,
                                func
                            );
                        }
                    }
                    _ => {
                        let key = key.unwrap_or("None");
                        let func = func.unwrap_or("None");
                        logging!(
                            error,
                            Type::Hotkey,
                            "Invalid hotkey configuration: `{}`:`{}`",
                            key,
                            func
                        );
                    }
                }
            }
            self.current.store(Arc::new(hotkeys));
        } else {
            logging!(debug, Type::Hotkey, "No hotkeys configured");
        }

        Ok(())
    }

    pub fn reset(&self) -> Result<()> {
        let mut hotkeys: HashMap<u32, HotKey> = {
            let mut registered = self.registered.write();
            registered.drain().map(|(id, entry)| (id, entry.hotkey)).collect()
        };

        crate::desktop::dispatch(move || {
            {
                let mut registered = Self::global().registered.write();
                for (id, entry) in registered.drain() {
                    hotkeys.insert(id, entry.hotkey);
                }
            }
            if hotkeys.is_empty() {
                return;
            }
            let list: Vec<HotKey> = hotkeys.into_values().collect();
            HOTKEY_MANAGER.with(|cell| {
                if let Some(manager) = cell.borrow().as_ref()
                    && let Err(err) = manager.unregister_all(&list)
                {
                    logging!(warn, Type::Hotkey, "Failed to unregister all hotkeys: {err}");
                }
            });
        })
    }

    /// Register a hotkey with string-based function (backward compatibility)
    pub async fn register(&self, hotkey: &str, func: &str) -> Result<()> {
        let function = HotkeyFunction::from_str(func)?;
        self.register_hotkey_with_function(hotkey, function).await
    }

    pub fn unregister(&self, hotkey: &str) -> Result<()> {
        let parsed = parse_hotkey(hotkey)?;
        let id = parsed.id();
        let was_registered = self.registered.write().remove(&id).is_some();
        let hotkey_owned = hotkey.to_owned();

        crate::desktop::dispatch(move || {
            let removed_on_main = Self::global().registered.write().remove(&id).is_some();
            HOTKEY_MANAGER.with(|cell| {
                if let Some(manager) = cell.borrow().as_ref() {
                    if let Err(err) = manager.unregister(parsed) {
                        if was_registered || removed_on_main {
                            logging!(
                                warn,
                                Type::Hotkey,
                                "Failed to unregister hotkey `{hotkey_owned}`: {err}"
                            );
                        }
                    } else {
                        logging!(debug, Type::Hotkey, "Unregister hotkey {}", hotkey_owned);
                    }
                }
            });
        })
    }

    pub async fn update(&self, new_hotkeys: Vec<String>) -> Result<()> {
        // Extract current hotkeys before async operations
        let current_hotkeys = &*self.current.load();
        let old_map = Self::get_map_from_vec(current_hotkeys);
        let new_map = Self::get_map_from_vec(&new_hotkeys);

        let (del, add) = Self::get_diff(old_map, new_map);

        del.iter().for_each(|key| {
            let _ = self.unregister(key);
        });

        for (key, func) in add.iter() {
            self.register(key, func).await?;
        }

        // Update the current hotkeys after all async operations
        self.current.store(Arc::new(new_hotkeys));
        Ok(())
    }

    fn get_map_from_vec(hotkeys: &[String]) -> HashMap<&str, &str> {
        let mut map = HashMap::new();

        hotkeys.iter().for_each(|hotkey| {
            let mut iter = hotkey.split(',');
            let func = iter.next();
            let key = iter.next();

            if let (Some(func), Some(key)) = (func, key) {
                let func = func.trim();
                let key = key.trim();
                map.insert(key, func);
            }
        });
        map
    }

    fn get_diff<'a>(
        old_map: HashMap<&'a str, &'a str>,
        new_map: HashMap<&'a str, &'a str>,
    ) -> (Vec<&'a str>, Vec<(&'a str, &'a str)>) {
        let mut del_list = vec![];
        let mut add_list = vec![];

        old_map.iter().for_each(|(&key, func)| {
            match new_map.get(key) {
                Some(new_func) => {
                    if new_func != func {
                        del_list.push(key);
                        add_list.push((key, *new_func));
                    }
                }
                None => del_list.push(key),
            };
        });

        new_map.iter().for_each(|(&key, &func)| {
            if !old_map.contains_key(key) {
                add_list.push((key, func));
            }
        });

        (del_list, add_list)
    }
}
