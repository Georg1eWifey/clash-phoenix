use crate::{
    config::Config,
    core::{timer::Timer, tray::Tray},
    process::AsyncHandler,
};

use phoenix_logging::{Type, logging};
use phoenix_task::countdown::{self, Countdown};

use crate::utils::window_manager::WindowManager;
use anyhow::Result;
use std::future::Future;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LightweightState {
    Normal = 0,
    In = 1,
    Exiting = 2,
}

impl From<u8> for LightweightState {
    fn from(v: u8) -> Self {
        match v {
            1 => Self::In,
            2 => Self::Exiting,
            _ => Self::Normal,
        }
    }
}

impl LightweightState {
    const fn as_u8(self) -> u8 {
        self as u8
    }
}

static LIGHTWEIGHT_STATE: AtomicU8 = AtomicU8::new(LightweightState::Normal as u8);

static TIMER_GENERATION: AtomicU64 = AtomicU64::new(0);

static COUNTDOWN: LazyLock<Countdown<u64>> =
    LazyLock::new(|| AsyncHandler::start_driver(countdown::new(prepare_countdown, enter_lightweight_on_timeout)));

#[inline]
fn get_state() -> LightweightState {
    LIGHTWEIGHT_STATE.load(Ordering::Acquire).into()
}

#[inline]
fn try_transition(from: LightweightState, to: LightweightState) -> bool {
    LIGHTWEIGHT_STATE
        .compare_exchange(from.as_u8(), to.as_u8(), Ordering::AcqRel, Ordering::Relaxed)
        .is_ok()
}

#[inline]
fn record_state_and_log(state: LightweightState) {
    LIGHTWEIGHT_STATE.store(state.as_u8(), Ordering::Release);
    match state {
        LightweightState::Normal => logging!(info, Type::Lightweight, "轻量模式已关闭"),
        LightweightState::In => logging!(info, Type::Lightweight, "轻量模式已开启"),
        LightweightState::Exiting => logging!(info, Type::Lightweight, "正在退出轻量模式"),
    }
}

#[inline]
pub fn is_in_lightweight_mode() -> bool {
    get_state() == LightweightState::In
}

async fn refresh_lightweight_tray_state() {
    if let Err(err) = Tray::global().update_menu().await {
        logging!(warn, Type::Lightweight, "更新托盘轻量模式状态失败: {err}");
    }
}

pub async fn auto_lightweight_boot() -> Result<()> {
    let verge_config = Config::verge().await;
    let is_enable_auto = verge_config.data_arc().enable_auto_light_weight_mode.unwrap_or(false);
    let is_silent_start = verge_config.data_arc().enable_silent_start.unwrap_or(false);
    if is_enable_auto && verge_config.latest_arc().enable_auto_light_weight_mode.unwrap_or(false) {
        enable_auto_light_weight_mode().await;
    }
    if is_silent_start && !WindowManager::has_main_window() {
        entry_lightweight_mode().await;
    }
    Ok(())
}

pub async fn enable_auto_light_weight_mode() {
    if let Err(e) = Timer::global().init().await {
        logging!(error, Type::Lightweight, "Failed to initialize timer: {e}");
        return;
    }
    logging!(info, Type::Lightweight, "开启自动轻量模式");
}

pub fn disable_auto_light_weight_mode() {
    logging!(info, Type::Lightweight, "关闭自动轻量模式");
    TIMER_GENERATION.fetch_add(1, Ordering::AcqRel);
    COUNTDOWN.disarm();
}

pub async fn entry_lightweight_mode() -> bool {
    let entered = begin_lightweight_mode();
    if entered {
        COUNTDOWN.disarm();
        refresh_lightweight_tray_state().await;
    }
    entered
}

/// [`entry_lightweight_mode`] for a button, which has to say why nothing happened.
pub async fn request_lightweight_mode() -> Result<()> {
    anyhow::ensure!(
        super::tray::has_main_tray(),
        "Lightweight mode needs a working system tray"
    );
    entry_lightweight_mode().await;
    Ok(())
}

fn begin_lightweight_mode() -> bool {
    if !super::tray::has_main_tray() {
        return false;
    }
    if !try_transition(LightweightState::Normal, LightweightState::In) {
        logging!(debug, Type::Lightweight, "无需进入轻量模式，跳过调用");
        return false;
    }
    record_state_and_log(LightweightState::In);
    WindowManager::destroy_main_window();
    true
}

pub async fn exit_lightweight_mode() -> bool {
    if !try_transition(LightweightState::In, LightweightState::Exiting) {
        logging!(
            debug,
            Type::Lightweight,
            "轻量模式不在退出条件（可能已退出或正在退出），跳过调用"
        );
        return false;
    }
    record_state_and_log(LightweightState::Exiting);
    WindowManager::show_main_window().await;
    COUNTDOWN.disarm();
    record_state_and_log(LightweightState::Normal);
    refresh_lightweight_tray_state().await;
    true
}

pub async fn add_light_weight_timer() {
    let generation = TIMER_GENERATION.load(Ordering::Acquire);
    if auto_light_weight_is_enabled().await {
        COUNTDOWN.arm(generation);
    }
}

async fn auto_light_weight_is_enabled() -> bool {
    let verge = Config::verge().await;
    // A disable applies before persistence. A rollback restores eligibility for future hides.
    verge.data_arc().enable_auto_light_weight_mode.unwrap_or(false)
        && verge.latest_arc().enable_auto_light_weight_mode.unwrap_or(false)
}

pub fn window_activated() {
    TIMER_GENERATION.fetch_add(1, Ordering::AcqRel);
    COUNTDOWN.disarm();
}

fn prepare_countdown(generation: u64) -> Option<impl Future<Output = Duration>> {
    if generation != TIMER_GENERATION.load(Ordering::Acquire) {
        return None;
    }

    Some(async {
        let minutes = Config::verge().await.data_arc().auto_light_weight_minutes.unwrap_or(10);
        logging!(
            info,
            Type::Timer,
            "Lightweight mode timer set, entering lightweight mode in {} minutes",
            minutes
        );
        Duration::from_secs(minutes.saturating_mul(60))
    })
}

fn enter_lightweight_on_timeout(generation: u64) {
    if generation != TIMER_GENERATION.load(Ordering::Acquire) {
        return;
    }

    logging!(
        info,
        Type::Timer,
        "Lightweight mode timer expired, entering lightweight mode"
    );
    if begin_lightweight_mode() {
        AsyncHandler::spawn(refresh_lightweight_tray_state);
    }
}
