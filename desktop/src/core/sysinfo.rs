//! Facts about this machine and process for diagnostics and privilege checks.

use std::{
    ffi::OsString,
    fmt::{Debug, Display},
    sync::OnceLock,
    time::Instant,
};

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
    is_process_elevated().unwrap_or(false)
}

/// Whether the current process token holds administrator privileges.
#[cfg(windows)]
pub fn is_process_elevated() -> std::io::Result<bool> {
    use std::io::Error;
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(Error::last_os_error());
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = size_of::<TOKEN_ELEVATION>() as u32;
    let read = unsafe { GetTokenInformation(token, TokenElevation, (&raw mut elevation).cast(), size, &mut size) };
    // Closing the handle may replace the error of a failed query.
    let result = if read == 0 {
        Err(Error::last_os_error())
    } else {
        Ok(elevation.TokenIsElevated != 0)
    };
    unsafe { CloseHandle(token) };
    result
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

/// The addresses of the interfaces that [`list_network_interfaces`] names.
pub fn network_interface_addresses() -> network_interface::Result<Vec<network_interface::NetworkInterface>> {
    use network_interface::{NetworkInterface, NetworkInterfaceConfig as _};

    let names = list_network_interfaces();
    let mut interfaces = NetworkInterface::show()?;
    interfaces.retain(|interface| names.contains(&interface.name));
    Ok(interfaces)
}

pub fn system_hostname() -> String {
    match gethostname().into_string() {
        Ok(name) => name,
        Err(os_string) => {
            let fallback = format!("{os_string:?}");
            fallback.trim_matches('"').to_string()
        }
    }
}

#[cfg(windows)]
fn gethostname() -> OsString {
    use std::os::windows::ffi::OsStringExt as _;
    use windows_sys::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW};

    let mut size = 0;
    // The first call only reports the size, including the terminator.
    unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, std::ptr::null_mut(), &mut size) };
    let mut buffer = vec![0u16; size as usize];
    if unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, buffer.as_mut_ptr(), &mut size) } == 0 {
        return OsString::new();
    }
    buffer.truncate(size as usize);
    OsString::from_wide(&buffer)
}

#[cfg(unix)]
fn gethostname() -> OsString {
    use std::os::unix::ffi::OsStringExt as _;

    // Longer than any supported system allows, so the name always ends with a terminator.
    let mut buffer = vec![0u8; 512];
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return OsString::new();
    }
    let length = buffer.iter().position(|&byte| byte == 0).unwrap_or(buffer.len());
    buffer.truncate(length);
    OsString::from_vec(buffer)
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
        .map_or_default(|platform| platform.read().appinfo.app_startup_time.elapsed())
}

pub fn is_admin() -> bool {
    PLATFORM
        .get()
        .is_some_and(|platform| platform.read().appinfo.app_is_admin)
}

pub fn diagnostic_info() -> String {
    PLATFORM.get().map_or_default(|platform| platform.read().to_string())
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
