mod announce;
pub use announce::{Refresh, announce};
pub mod desktop;
pub mod handle;
pub mod notification;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeStatus {
    ImportSubUrlOk,
    ImportSubUrlError,
    SetConfigError,
    CoreStartError,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    ServiceCoreRepairRequired,
    ServiceCoreAppDataNotOwned,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    ServiceCoreSidecarFallback,
    DnsOverrideAutoDisabled,
    EnhanceDiscardedKeys,
    EnhanceRetiredKeys,
    TunModeAutoDisabled,
    TunModeAutoDisableFailed,
    AppRestartCoreStopFailed,
    AppQuitCoreStopFailed,
    UpdateWithClashProxy,
    UpdateFailedEvenWithClash,
    ReactivateProfilesError,
    UpdateFailed,
    ConfigValidateBootError,
    ConfigValidateError,
    ConfigValidateProcessTerminated,
    ConfigValidateScriptError,
    ConfigValidateScriptSyntaxError,
    ConfigValidateScriptMissingMain,
    ConfigValidateFileNotFound,
    ConfigValidateYamlSyntaxError,
    ConfigValidateYamlReadError,
    ConfigValidateYamlMappingError,
    ConfigValidateMergeSyntaxError,
    ConfigValidateMergeMappingError,
    ConfigCoreChangeSuccess,
    ConfigCoreChangeError,
    MixedPortFallback,
    MixedPortFallbackError,
}
