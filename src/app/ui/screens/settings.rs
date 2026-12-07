use crate::app::InputCommand;
use crate::app::command::{move_next, move_prev};
use crate::app::ui::header::show_header_row;
use crate::app::ui::theme::Theme;
use crate::app::ui::widgets::smooth_scroll_area;
use crate::i18n::{I18n, arg_string};
use crate::{App, AppCommand, AppState, Locale};
use crate::settings::{StreamProfile, VideoQuality};
use anyhow::Result;
use fluent_bundle::FluentArgs;

#[derive(Clone, PartialEq)]
pub enum Command {
    ToggleLocaleExpanded,
    SetLocale(Locale),
    SetSwapShouldersAndTriggers { title_id: String, enabled: bool },
    SetRearTouchEnabled { title_id: String, enabled: bool },
    SetFrontTouchAuxiliaryButtons { title_id: String, enabled: bool },
    SetFrontTouchStickClicks { title_id:String, enabled:bool },
    SetShowStreamDebugInfo(bool),
    CycleHudPage,
    CycleHudOpacity,
    SetStreamProfile(StreamProfile),
    SetVideoQuality(VideoQuality),
    SetCloudRegion(Option<String>),
    CycleNativeDeadzone,
    ToggleLab(u8),
    CycleControl(usize),
    ResetControls,
    SetCategory(u8),
    SelectRow(usize),
    UpdateChannel, UpdateAuto, CheckUpdate, DownloadUpdate, CancelUpdate,
}

#[derive(Clone)]
enum SettingsRow {
    LocaleToggle,
    LocaleOption(Locale),
    GameSwap { title_id: String, enabled: bool },
    GameRearTouch { title_id: String, enabled: bool },
    GameFrontTouchAuxiliary { title_id: String, enabled: bool },
    GameFrontTouchStickClicks { title_id:String, enabled:bool },
    StreamDebug(bool),
    HudPage,
    HudOpacity,
    StreamingProfile(StreamProfile),
    VideoQuality(VideoQuality),
    CloudRegion,
    NativeDeadzone,
    Lab(u8),
    Control(usize),
    ResetControls,
    UpdateChannel, UpdateAuto, CheckUpdate, DownloadUpdate,
    Back,
}

fn settings_rows(app: &App) -> Vec<SettingsRow> {
    let AppState::Settings {
        title_id,
        locale_expanded,
        ..
    } = &app.state
    else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    rows.push(SettingsRow::LocaleToggle);
    if *locale_expanded {
        rows.extend(Locale::ALL.iter().copied().map(SettingsRow::LocaleOption));
    }
    {
        let title_id = crate::settings::control_profile_key(title_id.as_deref()).to_owned();
        let enabled = app
            .settings
            .game_profile(&title_id)
            .is_some_and(|profile| profile.swap_shoulders_and_triggers);
        rows.push(SettingsRow::GameSwap {
            title_id: title_id.clone(),
            enabled,
        });
        let enabled = app
            .settings
            .game_profile(&title_id)
            .is_none_or(|profile| profile.rear_touch_enabled);
        rows.push(SettingsRow::GameRearTouch {
            title_id: title_id.clone(),
            enabled,
        });
        let enabled = app
            .settings
            .game_profile(&title_id)
            .is_some_and(|profile| profile.front_touch_auxiliary_buttons);
        rows.push(SettingsRow::GameFrontTouchAuxiliary { title_id:title_id.clone(), enabled });
        let enabled=app.settings.game_profile(&title_id).is_some_and(|p|p.front_touch_stick_clicks);
        rows.push(SettingsRow::GameFrontTouchStickClicks{title_id,enabled});
    }
    if app.service.api.config.cloud.regions.len() > 1 {
        rows.push(SettingsRow::CloudRegion);
    }
    rows.push(SettingsRow::StreamingProfile(app.settings.stream_profile));
    rows.extend(VideoQuality::ALL.into_iter().map(SettingsRow::VideoQuality));
    rows.push(SettingsRow::StreamDebug(
        app.settings.show_stream_debug_info,
    ));
    rows.push(SettingsRow::HudPage);
    rows.push(SettingsRow::HudOpacity);
    rows.extend([1u8, 2, 3].into_iter().map(SettingsRow::Lab));
    rows.push(SettingsRow::NativeDeadzone);
    rows.extend((0..16).map(SettingsRow::Control));
    rows.push(SettingsRow::ResetControls);
    rows.extend([SettingsRow::UpdateChannel,SettingsRow::UpdateAuto,SettingsRow::CheckUpdate,SettingsRow::DownloadUpdate]);
    rows.push(SettingsRow::Back);
    rows.into_iter().filter(|row|matches!(row,SettingsRow::Back)||row_category(row)==app.settings_category).collect()
}
fn row_category(row:&SettingsRow)->u8{match row{SettingsRow::LocaleToggle|SettingsRow::LocaleOption(_)|SettingsRow::CloudRegion=>0,SettingsRow::StreamingProfile(_)|SettingsRow::VideoQuality(_)|SettingsRow::Lab(3)=>1,SettingsRow::Lab(2)=>2,SettingsRow::GameSwap{..}|SettingsRow::GameRearTouch{..}|SettingsRow::GameFrontTouchAuxiliary{..}|SettingsRow::GameFrontTouchStickClicks{..}|SettingsRow::NativeDeadzone|SettingsRow::Control(_)|SettingsRow::ResetControls=>3,SettingsRow::Lab(_)=>4,SettingsRow::UpdateChannel|SettingsRow::UpdateAuto|SettingsRow::CheckUpdate|SettingsRow::DownloadUpdate=>5,SettingsRow::StreamDebug(_)|SettingsRow::HudPage|SettingsRow::HudOpacity=>6,SettingsRow::Back=>7}}

/// Editable settings, persisted immediately on each change. Every interactive row is a
/// `SelectableLabel` (`focus_row`) addressed by one flat index, so
/// D-pad + Confirm can reach every row, not just touch.
pub(crate) fn show(ctx:&egui::Context,app:&App,commands:&mut Vec<AppCommand>){
    let theme=Theme::dark();let i18n=I18n::new(app.settings.locale);
    let AppState::Settings{selected,title_id,..}=&app.state else{return;};
    let pt=app.settings.locale.as_str().starts_with("pt");
    let categories=if pt{["Geral","Vídeo e streaming","Áudio","Controles","Desempenho","Atualizações","Diagnósticos","Sobre"]}else{["General","Video and streaming","Audio","Controls","Performance","Updates","Diagnostics","About"]};
    let mut frame=egui::Frame::central_panel(&ctx.style());frame.fill=egui::Color32::from_rgb(17,19,17);
    egui::CentralPanel::default().frame(frame).show(ctx,|ui|{
        show_header_row(ui,app,theme,&i18n,None);ui.separator();
        ui.visuals_mut().selection.bg_fill=theme.accent;ui.visuals_mut().selection.stroke.color=egui::Color32::WHITE;
        egui::TopBottomPanel::bottom("settings_footer").resizable(false).show_inside(ui,|ui|{
            ui.horizontal(|ui|{ui.colored_label(egui::Color32::from_rgb(121,211,93),if pt{"X Selecionar"}else{"X Select"});ui.label(if pt{"O Voltar"}else{"O Back"});ui.label(if pt{"L/R Categorias"}else{"L/R Categories"});});
        });
        let width=(ui.available_width()*0.37).clamp(170.0,260.0);
        egui::SidePanel::left("settings_categories").resizable(false).exact_width(width).frame(egui::Frame::NONE.fill(egui::Color32::from_rgb(17,19,17)).inner_margin(6)).show_inside(ui,|ui|{
            for (index,label) in categories.iter().enumerate(){
                let active=app.settings_category as usize==index;
                let button=egui::Button::new(egui::RichText::new(*label).size(17.0).color(egui::Color32::WHITE)).fill(if active{theme.accent}else{egui::Color32::from_rgb(32,36,32)});
                if ui.add_sized(egui::vec2(ui.available_width(),35.0),button).clicked(){commands.push(Command::SetCategory(index as u8).into());}
            }
        });
        ui.vertical(|ui|{
            ui.heading(egui::RichText::new(categories[app.settings_category.min(7) as usize]).size(23.0).color(theme.text_bright));ui.add_space(5.0);
            let selection_id=ui.make_persistent_id("settings_last_selection");
            let selection=(app.settings_category,*selected);
            let changed=ui.data(|d|d.get_temp::<(u8,usize)>(selection_id))!=Some(selection);
            ui.data_mut(|d|d.insert_temp(selection_id,selection));
            smooth_scroll_area(ui,"settings_category_rows",|ui|{
                if app.settings_category==1{ui.small(if pt{"720p · Cadência adaptativa automática"}else{"720p · Automatic adaptive cadence"});ui.colored_label(egui::Color32::YELLOW,if crate::streaming::video::api_internal::enabled(){if pt{"B438 experimental: API interna ativa, BGR565 obrigatório. Outros formatos requerem Public e reinício."}else{"B438 experimental: internal API active, BGR565 required. Other formats require Public and restart."}}else{if pt{"API pública ativa. Reinicie para trocar o decoder."}else{"Public API active. Restart to change decoder."}});}
                if app.settings_category==4{ui.small(if pt{"Sincronização extrema: automática"}else{"Extreme synchronization: automatic"});}
                if app.settings_category==3{ui.small(if pt{"Gamepad RAW: automático"}else{"RAW gamepad: automatic"});}
                if app.settings_category==3 && title_id.is_none(){
                    ui.small(if pt{"Perfil de controles: Xbox local (xHome)"}else if app.settings.locale.as_str().starts_with("fr"){"Profil des commandes : Xbox locale (xHome)"}else{"Control profile: local Xbox (xHome)"});
                }
                if app.settings_category==5{
                    ui.label(format!("{} {}",if pt{"Versão instalada:"}else{"Installed version:"},env!("CARGO_PKG_VERSION")));
                    let r=app.updater.report();
                    let label=match r.phase{
                        crate::updates::Phase::Idle=>if pt{"Pronto"}else{"Ready"},
                        crate::updates::Phase::Checking=>if pt{"Verificando..."}else{"Checking..."},
                        crate::updates::Phase::Current=>if pt{"Já atualizado"}else{"Up to date"},
                        crate::updates::Phase::Available=>if pt{"Atualização disponível"}else{"Update available"},
                        crate::updates::Phase::Downloading=>if pt{"Baixando"}else{"Downloading"},
                        crate::updates::Phase::Preparing=>if pt{"Preparando instalação"}else{"Preparing installation"},
                        crate::updates::Phase::Ready=>if pt{"Reiniciando"}else{"Restarting"},
                        crate::updates::Phase::Cancelled=>if pt{"Cancelado"}else{"Cancelled"},
                        crate::updates::Phase::Manual=>if pt{"Instalação manual necessária"}else{"Manual installation required"},
                        crate::updates::Phase::Error=>if pt{"Falha na atualização"}else{"Update error"},
                    };
                    ui.colored_label(theme.accent,format!("{label} {}",r.tag));
                    if !r.detail.is_empty(){ui.small(&r.detail);}
                    if !app.update_idle(){ui.colored_label(egui::Color32::YELLOW,if pt{"Encerre a transmissão ou conexão para instalar. Canal e busca continuam disponíveis."}else{"End the stream or connection to install. Channel and check remain available."});}
                    if crate::update_install::blocked(){ui.colored_label(egui::Color32::YELLOW,if pt{"Instalação direta bloqueada por uma transação anterior. A busca funciona; reinstale o VPK oficial se necessário."}else{"Direct install blocked by a previous transaction. Checks still work; reinstall the official VPK if necessary."});}
                    if !r.notes.is_empty()&&matches!(r.phase,crate::updates::Phase::Available|crate::updates::Phase::Manual){ui.collapsing(if pt{"Notas da versão"}else{"Release notes"},|ui|{ui.small(&r.notes);});}
                    ui.small(if pt{"Instalação fora do jogo. Não desligue durante o reinício."}else{"Installs outside gameplay. Do not power off during restart."});
                }
                if app.settings_category==7{ui.label(format!("GreenVita {}",env!("CARGO_PKG_VERSION")));ui.small("Day-OS/green-vita · joaopedr00000/green-vita-xconsole");}
                if app.settings_category==1{ui.small(if pt{"Qualidade de imagem: vale ao iniciar a próxima transmissão. NV12 é o padrão experimental; não altera a taxa de quadros."}else{"Image quality: applies on the next stream. NV12 is the experimental default; does not change frame rate."});if crate::settings::video_quality_fallback(){ui.colored_label(egui::Color32::YELLOW,if pt{"Última alocação: retorno automático ao BGR565."}else{"Last allocation: automatic fallback to BGR565."});}}
                for (index,row) in settings_rows(app).iter().enumerate(){
                    let label=row_label(app,&i18n,row,pt);
                    let active=*selected==index;
                    let button=egui::Button::new(egui::RichText::new(label).size(16.0).color(if active{egui::Color32::WHITE}else{theme.text_bright})).fill(if active{theme.accent}else{egui::Color32::from_rgb(37,41,37)});
                    let response=ui.add_sized(egui::vec2(ui.available_width(),34.0),button);
                    if active&&changed{response.scroll_to_me(Some(egui::Align::Center));}
                    if response.clicked(){
                        // Keep touch and controller on exactly the same activation path.
                        commands.push(Command::SelectRow(index).into());
                    }
                    if let SettingsRow::VideoQuality(v)=row{ui.small(video_quality_description(*v,pt));}
                }
                if app.settings_category==0{ui.small(host_text(&i18n,"settings-cloud-host",&app.service.api.config.cloud.host));ui.small(host_text(&i18n,"settings-home-host",&app.service.api.config.home.host));}
                if app.settings_category==6{ui.small(i18n.text("settings-wifi-turbo-hint"));}
            });
        });
    });
}
fn row_label(app:&App,i18n:&I18n,row:&SettingsRow,pt:bool)->String{
    let state=|v:bool|if pt{if v{"Ativado"}else{"Desativado"}}else{if v{"On"}else{"Off"}};
    match row{
        SettingsRow::LocaleToggle=>format!("{}: {} ›",i18n.text("settings-locale"),app.settings.locale.label()),
        SettingsRow::LocaleOption(l)=>format!("{} {}",if *l==app.settings.locale{"✓"}else{""},l.label()),
        SettingsRow::GameSwap{enabled,..}=>format!("{}: {}",i18n.text("settings-swap-shoulders-triggers"),state(*enabled)),
        SettingsRow::GameRearTouch{enabled,..}=>format!("{}: {}",i18n.text("settings-rear-touch-enabled"),state(*enabled)),
        SettingsRow::GameFrontTouchAuxiliary{enabled,..}=>format!("{}: {}",i18n.text("settings-front-touch-auxiliary-buttons"),state(*enabled)),
        SettingsRow::GameFrontTouchStickClicks{enabled,..}=>format!("{}: {}",i18n.text("settings-front-touch-stick-clicks"),state(*enabled)),
        SettingsRow::CloudRegion=>{let host=app.settings.preferred_cloud_region.as_deref();let name=host.and_then(|h|app.service.api.config.cloud.regions.iter().find(|r|r.host==h)).map(|r|r.name.as_str()).unwrap_or("Auto");format!("{}: {name} ›",i18n.text("settings-cloud-region"))},
        SettingsRow::StreamingProfile(p)=>format!("{}: {} ›",i18n.text("settings-stream-profile"),i18n.text(match p{StreamProfile::LowLatency=>"settings-profile-low",StreamProfile::Balanced=>"settings-profile-balanced",StreamProfile::Quality=>"settings-profile-quality"})),
        SettingsRow::VideoQuality(v)=>format!("{} {}",if *v==app.settings.video_quality{"✓"}else{""},match (*v,pt){(VideoQuality::Stable,true)=>"Estável (BGR565)",(VideoQuality::LowLatency,true)=>"Qualidade com baixa latência (NV12)",(VideoQuality::HighFidelity,true)=>"Alta Fidelidade (RGBA8888)",(VideoQuality::Stable,false)=>"Stable (BGR565)",(VideoQuality::LowLatency,false)=>"Quality with low latency (NV12)",(VideoQuality::HighFidelity,false)=>"High Fidelity (RGBA8888)"}),
        SettingsRow::StreamDebug(v)=>format!("{}: {}",i18n.text("settings-stream-debug-info"),state(*v)),
        SettingsRow::HudPage=>{let pages=if pt{["Resumo","Rede avançada","Vídeo e áudio","Controles","Visão técnica","Benchmark 60 s"]}else{["Summary","Advanced network","Video and audio","Input","Technical overview","60s benchmark"]};format!("{}: {} ›",if pt{"Painel"}else{"Panel"},pages[app.settings.hud_page.min(5) as usize])},
        SettingsRow::HudOpacity=>format!("{}: {}% ›",if pt{"Opacidade"}else{"Opacity"},app.settings.hud_opacity),
        SettingsRow::Lab(3)=>format!("{}: {} ({}) ›",if pt{"Decoder no próximo início"}else{"Decoder on next launch"},if crate::streaming::video::api_internal::next_enabled(){"Internal BGR565"}else{"Public"},if pt{"reiniciar app"}else{"restart app"}),
        SettingsRow::Lab(1)=>format!("{}: {}",if pt{"Frequências de desempenho"}else{"Performance clocks"},state(app.settings.lab_performance_clocks)),
        SettingsRow::Lab(_)=>format!("{}: {}% ›",if pt{"Ganho de áudio"}else{"Audio gain"},app.settings.lab_audio_gain_percent.clamp(100,150)),
        SettingsRow::NativeDeadzone=>format!("{}: {}% ›",if pt{"Zona morta"}else{"Deadzone"},app.settings.native_deadzone_percent),
        SettingsRow::Control(i)=>{let labels=crate::streaming::input::CONTROL_LABELS;format!("{} → {} ›",labels[*i],labels.get(app.settings.control_map[*i] as usize).unwrap_or(&"Disabled"))},
        SettingsRow::ResetControls=>if pt{"Restaurar controles padrão"}else{"Restore default controls"}.into(),
        SettingsRow::UpdateChannel=>format!("{}: {}",if pt{"Canal"}else{"Channel"},if app.settings.update_beta{"Beta"}else if pt{"Estável"}else{"Stable"}),
        SettingsRow::UpdateAuto=>format!("{}: {}",if pt{"Atualizar automaticamente"}else{"Automatic install"},state(app.settings.update_automatic)),
        SettingsRow::CheckUpdate=>if pt{"Buscar atualizações"}else{"Check for updates"}.into(),
        SettingsRow::DownloadUpdate=>if pt{"Baixar, instalar e reiniciar"}else{"Download, install and restart"}.into(),
        SettingsRow::Back=>i18n.text("action-back"),
    }
}
fn video_quality_description(v:VideoQuality,pt:bool)->&'static str{match(v,pt){
 (VideoQuality::Stable,true)=>"Formato comprovado: prioriza estabilidade; pode reduzir a precisão de cores e degradês.",
 (VideoQuality::LowLatency,true)=>"Padrão experimental: menor memória de textura, baixa latência e vídeo YUV direto. Cores ainda em validação.",
 (VideoQuality::HighFidelity,true)=>"Maior precisão de cores e degradês; usa mais memória e pode aumentar a latência.",
 (VideoQuality::Stable,false)=>"Proven format: prioritizes stability; colors and gradients may lose precision.",
 (VideoQuality::LowLatency,false)=>"Experimental default: lower texture memory, low latency and direct YUV video. Colors still under validation.",
 (VideoQuality::HighFidelity,false)=>"Higher color precision and smoother gradients; uses more memory and may increase latency."
}}
fn host_text(i18n:&I18n,id:&'static str,host:&str)->String{let mut args=FluentArgs::new();args.set("host",arg_string(host));i18n.text_with(id,args)}

impl App {
    pub(crate) fn handle_settings_input(&mut self, command: InputCommand) -> Result<()> {
        let rows = settings_rows(self);
        match command {
            InputCommand::MoveUp => {
                if let AppState::Settings { selected, .. } = &mut self.state {
                    *selected = move_prev(*selected, rows.len());
                }
            }
            InputCommand::MoveDown => {
                if let AppState::Settings { selected, .. } = &mut self.state {
                    *selected = move_next(*selected, rows.len());
                }
            }
            InputCommand::MoveLeft | InputCommand::MoveRight => {let next=if command==InputCommand::MoveLeft{(self.settings_category+7)%8}else{(self.settings_category+1)%8};self.handle_settings_command(Command::SetCategory(next))?;}
            InputCommand::Confirm => self.confirm_settings_row(&rows)?,
            InputCommand::Back => self.leave_settings(),
        }

        Ok(())
    }

    /// Activates the selected row from D-pad input.
    fn confirm_settings_row(&mut self, rows: &[SettingsRow]) -> Result<()> {
        let AppState::Settings { selected, .. } = &self.state else {
            return Ok(());
        };
        let Some(row) = rows.get(*selected) else {
            self.leave_settings();
            return Ok(());
        };

        match row {
            SettingsRow::LocaleToggle => {
                return self.handle_settings_command(Command::ToggleLocaleExpanded);
            }
            SettingsRow::LocaleOption(locale) => {
                return self.handle_settings_command(Command::SetLocale(*locale));
            }
            SettingsRow::GameSwap { title_id, enabled } => {
                return self.handle_settings_command(Command::SetSwapShouldersAndTriggers {
                    title_id: title_id.clone(),
                    enabled: !enabled,
                });
            }
            SettingsRow::GameRearTouch { title_id, enabled } => {
                return self.handle_settings_command(Command::SetRearTouchEnabled {
                    title_id: title_id.clone(),
                    enabled: !enabled,
                });
            }
            SettingsRow::GameFrontTouchAuxiliary { title_id, enabled } => {
                return self.handle_settings_command(Command::SetFrontTouchAuxiliaryButtons {
                    title_id: title_id.clone(),
                    enabled: !enabled,
                });
            }
            SettingsRow::GameFrontTouchStickClicks{title_id,enabled}=>{
                return self.handle_settings_command(Command::SetFrontTouchStickClicks{title_id:title_id.clone(),enabled:!enabled});
            }
            SettingsRow::CloudRegion => {
                let regions = &self.service.api.config.cloud.regions;
                let next = match self.settings.preferred_cloud_region.as_deref() {
                    None => regions.first().map(|r| r.host.clone()),
                    Some(host) => regions.iter().position(|r| r.host == host)
                        .and_then(|index| regions.get(index + 1))
                        .map(|r| r.host.clone()),
                };
                return self.handle_settings_command(Command::SetCloudRegion(next));
            }
            SettingsRow::StreamingProfile(profile) => {
                let next = match profile {
                    StreamProfile::LowLatency => StreamProfile::Balanced,
                    StreamProfile::Balanced => StreamProfile::Quality,
                    StreamProfile::Quality => StreamProfile::LowLatency,
                };
                return self.handle_settings_command(Command::SetStreamProfile(next));
            }
            SettingsRow::VideoQuality(v)=>return self.handle_settings_command(Command::SetVideoQuality(*v)),
            SettingsRow::StreamDebug(enabled) => {
                return self.handle_settings_command(Command::SetShowStreamDebugInfo(!enabled));
            }
            SettingsRow::HudPage=>return self.handle_settings_command(Command::CycleHudPage),
            SettingsRow::HudOpacity=>return self.handle_settings_command(Command::CycleHudOpacity),
            SettingsRow::Lab(i)=>return self.handle_settings_command(Command::ToggleLab(*i)),
            SettingsRow::NativeDeadzone => return self.handle_settings_command(Command::CycleNativeDeadzone),
            SettingsRow::Control(index) => return self.handle_settings_command(Command::CycleControl(*index)),
            SettingsRow::ResetControls => return self.handle_settings_command(Command::ResetControls),
            SettingsRow::UpdateChannel=>return self.handle_settings_command(Command::UpdateChannel),
            SettingsRow::UpdateAuto=>return self.handle_settings_command(Command::UpdateAuto),
            SettingsRow::CheckUpdate=>return self.handle_settings_command(Command::CheckUpdate),
            SettingsRow::DownloadUpdate=>return self.handle_settings_command(Command::DownloadUpdate),
            SettingsRow::Back => {}
        }

        self.leave_settings();
        Ok(())
    }

    fn leave_settings(&mut self) {
        let state = std::mem::replace(&mut self.state, AppState::TitleList { selected: 0 });
        if let AppState::Settings { return_to, .. } = state {
            self.set_state(*return_to);
        } else {
            self.state = state;
        }
    }

    pub(crate) fn handle_settings_command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::SetCategory(category)=>{self.settings_category=category.min(7);if let AppState::Settings{selected,..}=&mut self.state{*selected=0;}}
            Command::SelectRow(index)=>{if let AppState::Settings{selected,..}=&mut self.state{*selected=index;}let rows=settings_rows(self);return self.confirm_settings_row(&rows);}
            Command::ToggleLocaleExpanded => {
                let expanded = matches!(
                    &self.state,
                    AppState::Settings {
                        locale_expanded: false,
                        ..
                    }
                );
                let selected = if expanded {
                    let current = Locale::ALL
                        .iter()
                        .position(|&locale| locale == self.settings.locale)
                        .unwrap_or(0);
                    1 + current
                } else {
                    0
                };
                if let AppState::Settings {
                    locale_expanded,
                    selected: current,
                    ..
                } = &mut self.state
                {
                    *locale_expanded = expanded;
                    *current = selected;
                }
            }
            Command::SetLocale(locale) => {
                self.set_locale(locale);
                if let AppState::Settings {
                    locale_expanded,
                    selected,
                    ..
                } = &mut self.state
                {
                    *locale_expanded = false;
                    *selected = 0;
                }
            }
            Command::SetSwapShouldersAndTriggers { title_id, enabled } => {
                self.settings
                    .set_swap_shoulders_and_triggers(title_id, enabled);
                self.settings.save();
            }
            Command::SetRearTouchEnabled { title_id, enabled } => {
                self.settings.set_rear_touch_enabled(title_id, enabled);
                self.settings.save();
            }
            Command::SetFrontTouchAuxiliaryButtons { title_id, enabled } => {
                self.settings
                    .set_front_touch_auxiliary_buttons(title_id, enabled);
                self.settings.save();
            }
            Command::SetFrontTouchStickClicks{title_id,enabled}=>{
                self.settings.set_front_touch_stick_clicks(title_id,enabled);
                self.settings.save();
            }
            Command::UpdateChannel=>{
                if !self.updater.busy(){
                    self.settings.update_beta=!self.settings.update_beta;
                    self.settings.save();
                    crate::diagnostics::step("updater_channel",if self.settings.update_beta{"BETA"}else{"STABLE"});
                    self.updater.check(self.settings.update_beta);
                }
            }
            Command::UpdateAuto=>{
                if !self.updater.busy(){
                    self.settings.update_automatic=!self.settings.update_automatic;
                    self.settings.save();
                    crate::diagnostics::step("updater_automatic",if self.settings.update_automatic{"ENABLED"}else{"DISABLED"});
                }
            }
            Command::CheckUpdate=>{
                crate::diagnostics::step("updater_button","CHECK");
                self.updater.check(self.settings.update_beta);
            }
            Command::DownloadUpdate=>{
                crate::diagnostics::step("updater_button","DOWNLOAD");
                if self.update_idle(){self.updater.download();}
                else{self.updater.notice("Finish the active stream or connection before installing.");}
            }
            Command::CancelUpdate=>self.updater.cancel(),
            Command::SetCloudRegion(region) => {
                let allowed = region.as_ref().is_none_or(|host| self.service.api.config.cloud
                    .regions.iter().any(|r| &r.host == host));
                if allowed {
                    self.settings.preferred_cloud_region = region.clone();
                    self.service.api.config.cloud.host = region.unwrap_or_else(||
                        self.service.api.config.cloud.default_host.clone());
                    self.service.api.apply_home_region(self.settings.preferred_cloud_region.as_deref());
                    self.settings.save();
                    self.service.refresh_xcloud_catalog_backend();
                }
            }
            Command::SetVideoQuality(v)=>{self.settings.video_quality=v;crate::settings::set_video_quality(v);self.settings.save();}
            Command::SetStreamProfile(profile) => {
                self.settings.stream_profile = profile;
                crate::settings::set_active_stream_profile(profile);
                self.settings.save();
            }
            Command::ToggleLab(i)=>{
                if i==3{crate::streaming::video::api_internal::toggle_next()?;return Ok(());}
                match i{1=>self.settings.lab_performance_clocks=!self.settings.lab_performance_clocks,2=>self.settings.lab_audio_gain_percent=match self.settings.lab_audio_gain_percent{100=>125,125=>150,_=>100},_=>{}}
                crate::experimental::configure(&self.settings);self.settings.save();
            }
            Command::CycleNativeDeadzone => {
                self.settings.native_deadzone_percent = match self.settings.native_deadzone_percent { 0=>4,4=>8,8=>12,12=>20,_=>0 };
                self.settings.save();
            }
            Command::CycleControl(index) => {
                if let Some(target) = self.settings.control_map.get_mut(index) { *target = ((*target as u16 + 1) % 17) as u8; }
                self.settings.save();
            }
            Command::ResetControls => {
                self.settings.control_map = crate::streaming::input::default_control_map();
                self.settings.native_deadzone_percent = 0;
                self.settings.save();
            }
            Command::CycleHudPage=>{self.settings.hud_page=(self.settings.hud_page.min(5)+1)%6;self.settings.save();}
            Command::CycleHudOpacity=>{self.settings.hud_opacity=match self.settings.hud_opacity{40=>60,60=>85,85=>100,_=>40};self.settings.save();}
            Command::SetShowStreamDebugInfo(enabled) => {
                self.settings.show_stream_debug_info = enabled;
                self.settings.save();
            }
        }

        Ok(())
    }

    pub(crate) fn set_locale(&mut self, locale: Locale) {
        if self.settings.locale == locale {
            return;
        }

        self.settings.locale = locale;
        self.service.api.config.locale = locale.as_str().to_owned();
        self.invalidate_catalog_for_locale_change();
        self.settings.save();
    }
}
