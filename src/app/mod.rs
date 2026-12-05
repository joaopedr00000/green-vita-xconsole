pub mod command;
mod entry;
mod image;
mod service;
mod state;
mod stream_session;
mod titles;
pub(crate) mod ui;

pub(crate) use crate::jobs::{PollJob, poll_job};
pub use command::{AppCommand, InputCommand, NavigationCommand};
pub use image::TitleImage;
pub(crate) use state::AppState;
pub(crate) use stream_session::{StreamStartTarget, StreamingSession, describe_stream_state};

use self::service::Service;
use self::ui::header::MenuState;
use crate::i18n::{I18n, arg_string};
use crate::settings::Settings;
use anyhow::Result;
use fluent_bundle::FluentArgs;
use std::fmt::Display;
use std::time::Instant;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(crate) struct TitleInitialOverlay {
    pub(crate) label: String,
    pub(crate) shown_at: Instant,
}

pub struct App {
    pub settings: Settings,
    pub(crate) service: Service,
    pub(crate) state: AppState,
    pub(crate) menu: MenuState,
    pub(crate) title_initial_overlay: Option<TitleInitialOverlay>,
    pub(crate) title_search_query: String,
    pub(crate) favorites_only: bool,
    pub(crate) favorites: std::collections::BTreeSet<String>,
    pub(crate) settings_category: u8,
    pub(crate) title_search_requested: bool,
    pub(crate) artwork_focus: Option<(String, Instant)>,
    pub(crate) artwork_retry: HashMap<(String, crate::api::catalog::worker::ImageKind), Instant>,
    /// At most one automatic stream rejoin per user-initiated launch.
    pub(crate) auto_reconnect_used: bool,
    pub(crate) updater: crate::updates::Updater,
    pub(crate) region_ping_ms: Arc<Mutex<HashMap<String, u64>>>, 
}

impl App {
    pub fn new() -> Result<Self> {
        let settings = Settings::load();
        crate::settings::set_active_stream_profile(settings.stream_profile);
        crate::settings::set_video_quality(settings.video_quality);
        let service = Service::new(settings.locale.as_str());
        let updater=crate::updates::Updater::new();
        updater.check(settings.update_beta);
        Ok(Self {
            service,
            state: AppState::InitializeAuthentication,
            menu: MenuState::default(),
            title_initial_overlay: None,
            title_search_query: String::new(),
            favorites_only:false,favorites:crate::favorites::load(),settings_category:0,
            title_search_requested: false,
            artwork_focus: None,
            artwork_retry: HashMap::new(),
            auto_reconnect_used: false,
            updater,
            region_ping_ms: Arc::new(Mutex::new(HashMap::new())), 
            settings,
        })
    }

    fn set_state(&mut self, state: AppState) {
        self.state = state;
        self.menu.open = false;
    }

    fn set_error_screen(&mut self, reason: impl Into<String>, details: impl Into<String>) {
        let reason = reason.into();
        let details = details.into();
        eprintln!("ERROR: {reason}");
        if !details.is_empty() {
            eprintln!("{details}");
        }
        self.set_state(AppState::Error {
            reason,
            details,
            retry_sign_in: false,
        });
    }

    fn localized_error(&self, reason_key: &'static str, error: impl Display) -> (String, String) {
        let i18n = I18n::new(self.settings.locale);
        let mut args = FluentArgs::new();
        args.set("error", arg_string(error.to_string()));
        (
            i18n.text(reason_key),
            i18n.text_with("error-technical-details", args),
        )
    }

    fn set_localized_error_screen(&mut self, reason_key: &'static str, error: impl Display) {
        let (reason, details) = self.localized_error(reason_key, error);
        self.set_error_screen(reason, details);
    }

    fn set_sign_in_error_screen(&mut self, error: impl Display) {
        let (reason, details) = self.localized_error("error-sign-in-request", error);
        self.set_state(AppState::Error {
            reason,
            details,
            retry_sign_in: true,
        });
    }

    fn localized_error_state(&self, reason_key: &'static str, error: impl Display) -> AppState {
        let (reason, details) = self.localized_error(reason_key, error);
        AppState::Error {
            reason,
            details,
            retry_sign_in: false,
        }
    }

    /// The active cloud title's display name - `None` for Home streams.
    fn active_title_name(&self) -> Option<String> {
        let title_id = self.state.active_title_id()?;
        Some(self.service.title_name_or_id(title_id))
    }
}

impl App{
 // Installation is separate from browsing update settings and checking releases.
 // No installation while starting, connecting or keeping a stream alive.
 pub(crate) fn update_idle(&self)->bool{
  fn safe(state:&AppState)->bool{match state{
   AppState::ModeSelect{..}|AppState::TitleList{..}|AppState::ConsoleList{..}
   |AppState::LoadingTitles(_)|AppState::LoadingConsoles(_)|AppState::LanguageSelect{..}
   |AppState::Error{..}=>true,
   AppState::Settings{return_to,..}=>safe(return_to),
   _=>false,
  }}
  safe(&self.state)
 }
 pub(crate) fn tick_update(&mut self){use crate::updates::Phase;if !self.update_idle(){return;}match self.updater.report().phase{Phase::Available if self.settings.update_automatic=>self.updater.download(),Phase::Ready=>{if self.updater.cancelled(){self.updater.cancel_ready();}else{crate::update_install::request();}},_=>{}}}
}
