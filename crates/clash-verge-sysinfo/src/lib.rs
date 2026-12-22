use std::{
    fmt::{Debug, Display},
    time::Instant,
};

use std::sync::OnceLock;

#[cfg(windows)]
use deelevate::{PrivilegeLevel, Token};
#[cfg(unix)]
pub use libc;
use parking_lot::RwLock;
use sysinfo::{Networks, System};

#[derive(Clone)]
pub struct SysInfo {
    system_name: String,
    system_version: String,
    system_kernel_version: String,
    system_arch: String,
}

impl Default for SysInfo {
    #[inline]
    fn default() -> Self {
        let system_name = System::name().unwrap_or_else(|_| "Null".into());
        let system_version = System::long_os_version().unwrap_or_else(|_| "Null".into());
        let system_kernel_version = System::kernel_version().unwrap_or_else(|_| "Null".into());
        let system_arch = System::cpu_arch();
        Self {
            system_name,
            system_version,
            system_kernel_version,
            system_arch,
        }
    }
}

#[derive(Clone)]
pub struct AppInfo {
    app_version: String,
    app_core_mode: String,
    pub app_startup_time: Instant,
    pub app_is_admin: bool,
}

impl Default for AppInfo {
    #[inline]
    fn default() -> Self {
        let app_version = "0.0.0".into();
        let app_core_mode = "NotRunning".into();
        let app_is_admin = false;
        let app_startup_time = Instant::now();
        Self {
            app_version,
            app_core_mode,
            app_startup_time,
            app_is_admin,
        }
    }
}

#[derive(Default, Clone)]
pub struct Platform {
    pub sysinfo: SysInfo,
    pub appinfo: AppInfo,
}

impl Debug for Platform {
    #[inline]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Platform")
            .field("system_name", &self.sysinfo.system_name)
            .field("system_version", &self.sysinfo.system_version)
            .field("system_kernel_version", &self.sysinfo.system_kernel_version)
            .field("system_arch", &self.sysinfo.system_arch)
            .field("app_version", &self.appinfo.app_version)
            .field("app_core_mode", &self.appinfo.app_core_mode)
            .field("app_is_admin", &self.appinfo.app_is_admin)
            .finish()
    }
}

impl Display for Platform {
    #[inline]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "System Name: {}\nSystem Version: {}\nSystem kernel Version: {}\nSystem Arch: {}\nPhoenix Version: {}\nRunning Mode: {}\nIs Admin: {}",
            self.sysinfo.system_name,
            self.sysinfo.system_version,
            self.sysinfo.system_kernel_version,
            self.sysinfo.system_arch,
            self.appinfo.app_version,
            self.appinfo.app_core_mode,
            self.appinfo.app_is_admin
        )
    }
}

impl Platform {
    #[inline]
    fn new() -> Self {
        Self::default()
    }
}

#[inline]
fn is_binary_admin() -> bool {
    #[cfg(not(windows))]
    unsafe {
        libc::geteuid() == 0
    }
    #[cfg(windows)]
    Token::with_current_process()
        .and_then(|token| token.privilege_level())
        .is_ok_and(|level| level != PrivilegeLevel::NotPrivileged)
}

#[inline]
#[cfg(unix)]
pub fn current_gid() -> u32 {
    unsafe { libc::getgid() }
}

#[inline]
pub fn list_network_interfaces() -> Vec<String> {
    let Ok(mut networks) = Networks::new() else {
        return Vec::new();
    };
    networks.refresh(false);
    networks
        .keys()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

static PLATFORM: OnceLock<RwLock<Platform>> = OnceLock::new();

pub fn init(version: &str) {
    PLATFORM.get_or_init(|| {
        let mut spec = Platform::new();
        spec.appinfo.app_version = version.to_owned();
        spec.appinfo.app_is_admin = is_binary_admin();
        RwLock::new(spec)
    });
}

pub fn set_app_core_mode(mode: impl Into<String>) {
    if let Some(platform) = PLATFORM.get() {
        platform.write().appinfo.app_core_mode = mode.into();
    }
}

pub fn get_app_uptime() -> std::time::Duration {
    PLATFORM
        .get()
        .map(|platform| platform.read().appinfo.app_startup_time.elapsed())
        .unwrap_or_default()
}

pub fn is_admin() -> bool {
    PLATFORM
        .get()
        .is_some_and(|platform| platform.read().appinfo.app_is_admin)
}

pub fn diagnostic_info() -> String {
    PLATFORM
        .get()
        .map(|platform| platform.read().to_string())
        .unwrap_or_default()
}

/// OS name and version for display, e.g. "Windows 11 (26100)".
pub fn os_info() -> String {
    let Some(platform) = PLATFORM.get() else {
        return String::new();
    };
    let info = &platform.read().sysinfo;
    let name = info.system_name.as_str();
    let version = info.system_version.as_str();
    let version = version
        .get(..name.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(name))
        .map_or(version, |_| version[name.len()..].trim());
    format!("{name} {version}")
}
