pub(crate) mod fonts;
pub mod header;
pub mod screens;
mod theme;
mod widgets;

use crate::{App, AppCommand, AppState};

pub fn build_ui(ctx: &egui::Context, app: &App, hold_progress: Option<f32>) -> Vec<AppCommand> {
    let mut commands = Vec::new();

    match &app.state {
        AppState::LanguageSelect { .. } => {
            screens::language_select::show(ctx, app, &mut commands);
        }
        AppState::Streaming(streaming) if streaming.paused => {
            screens::paused_overlay::show(ctx, app, &mut commands);
        }
        AppState::Streaming(_) => {
            screens::streaming::show(ctx, app, hold_progress);
        }
        AppState::TitleList { .. } | AppState::LoadingTitles(_) => {
            screens::title_list::show(ctx, app, &mut commands);
        }
        AppState::ConsoleList { .. } | AppState::LoadingConsoles(_) => {
            screens::console_list::show(ctx, app, &mut commands);
        }
        AppState::InitializeAuthentication
        | AppState::RequestingDeviceCode(_)
        | AppState::LoadingCredentials(_) => {
            screens::signing_in::show(ctx, app);
        }
        AppState::StartingStream { .. } | AppState::Connecting { .. } => {
            screens::connecting::show(ctx, app);
        }
        AppState::Error { .. } => {
            screens::error::show(ctx, app, &mut commands);
        }
        AppState::WaitingForDeviceAuthorization { .. } => {
            screens::token_setup::show(ctx, app);
        }
        AppState::ModeSelect { .. } => {
            screens::mode_select::show(ctx, app, &mut commands);
        }
        AppState::Settings { .. } => {
            screens::settings::show(ctx, app, &mut commands);
        }
    }

    if app.updater.busy(){let r=app.updater.report();let pt=app.settings.locale.as_str().starts_with("pt");egui::Window::new(if pt{"Atualização GreenVita"}else{"GreenVita update"}).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).fixed_size(egui::vec2(390.,150.)).show(ctx,|ui|{ui.heading(&r.tag);ui.label(match r.phase{crate::updates::Phase::Downloading=>if pt{"Baixando pacote..."}else{"Downloading update package..."},crate::updates::Phase::Preparing=>if pt{"Verificando e preparando backup..."}else{"Verifying and backing up..."},_=>if pt{"Preparado. Reiniciando..."}else{"Ready. Restarting..."}});ui.add(egui::ProgressBar::new(r.progress as f32/100.).show_percentage());ui.small(&r.detail);if ui.button(if pt{"Cancelar (O)"}else{"Cancel (O)"}).clicked(){commands.push(screens::settings::Command::CancelUpdate.into());}});}
    commands
}
