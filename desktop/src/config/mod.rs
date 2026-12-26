mod clash;
#[allow(clippy::module_inception)]
mod config;
pub(crate) mod dns;
mod encrypt;
mod mixed_port;
mod port;
mod prfitem;
pub(crate) mod profile_import;
pub mod profiles;
pub(crate) mod rules;
pub mod runtime;
pub(crate) mod snapshot;
pub(crate) mod transaction;
mod verge;

pub(crate) use self::config::Config;
pub(crate) use self::prfitem::{
    build_profile, build_remote_profile, download_subscription, prepare_remote_refresh, read_profile_item_file,
    subscription_proxy,
};
pub use self::{clash::*, encrypt::*, mixed_port::*, profiles::*, verge::*};
pub(crate) use phoenix_config_render::mihomo_yaml;
pub use phoenix_profile::{AdBlock, PrfExtra, PrfItem, PrfOption, PrfSelected};

macro_rules! patch_opt_field {
    ($lv:expr, $rv:expr, $key:tt) => {
        if ($rv.$key).is_some() {
            $lv.$key = $rv.$key.clone();
        }
    };
}
pub(crate) use patch_opt_field;

pub const DEFAULT_PAC: &str = r#"function FindProxyForURL(url, host) {
  return "PROXY 127.0.0.1:%mixed-port%; SOCKS5 127.0.0.1:%mixed-port%; DIRECT;";
}
"#;
