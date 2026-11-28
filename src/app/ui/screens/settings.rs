use crate::app::InputCommand;
use crate::app::command::{move_next, move_prev};
use crate::app::ui::header::show_header_row;
use crate::app::ui::theme::Theme;
use crate::app::ui::widgets::smooth_scroll_area;
use crate::i18n::{I18n, arg_string};
use crate::{App, AppCommand, AppState, Locale};
use crate::settings::StreamProfile;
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
    SetCloudRegion(Option<String>),
    CycleNativeDeadzone,
    ToggleLab(u8),
    CycleControl(usize),
    ResetControls,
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
    CloudRegion,
    NativeDeadzone,
    Lab(u8),
    Control(usize),
    ResetControls,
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
    if let Some(title_id) = title_id.clone() {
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
    rows.push(SettingsRow::StreamDebug(
        app.settings.show_stream_debug_info,
    ));
    rows.push(SettingsRow::HudPage);
    rows.push(SettingsRow::HudOpacity);
    rows.extend([1u8, 2, 3, 4, 5].into_iter().map(SettingsRow::Lab));
    rows.push(SettingsRow::NativeDeadzone);
    rows.extend((0..16).map(SettingsRow::Control));
    rows.push(SettingsRow::ResetControls);
    rows.push(SettingsRow::Back);
    rows
}

/// Editable settings, persisted immediately on each change. Every interactive row is a
/// `SelectableLabel` (`focus_row`) addressed by one flat index, so
/// D-pad + Confirm can reach every row, not just touch.
pub(crate) fn show(ctx: &egui::Context, app: &App, commands: &mut Vec<AppCommand>) {
    let theme = Theme::dark();
    let i18n = I18n::new(app.settings.locale);
    let AppState::Settings {
        title_id,
        locale_expanded,
        selected,
        ..
    } = &app.state
    else {
        return;
    };
    let title_id = title_id.clone();
    let locale_expanded = *locale_expanded;
    let selected_index = *selected;
    let mut frame = egui::Frame::central_panel(&ctx.style());
    frame.fill = theme.background;
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        show_header_row(ui, app, theme, &i18n, None);
        ui.separator();
        let locale = app.settings.locale;
        let mut row_index = 0;

        ui.visuals_mut().selection.bg_fill = theme.accent;
        ui.visuals_mut().selection.stroke.color = egui::Color32::WHITE;

        smooth_scroll_area(ui, "settings_scroll", |ui| {
            ui.heading(egui::RichText::new(i18n.text("settings-locale")).color(theme.text_bright));
            ui.vertical(|ui| {
                let toggle_label = format!(
                    "{}  {}",
                    locale.label(),
                    if locale_expanded { "v" } else { ">" }
                );
                if focus_row(ui, selected_index == row_index, toggle_label) {
                    commands.push(Command::ToggleLocaleExpanded.into());
                }
                row_index += 1;

                if locale_expanded {
                    for option in Locale::ALL.iter().copied() {
                        let mut text = egui::RichText::new(option.label());
                        if locale == option {
                            text = text.color(theme.accent).strong();
                        }
                        if focus_row(ui, selected_index == row_index, text) {
                            commands.push(Command::SetLocale(option).into());
                        }
                        row_index += 1;
                    }
                }

                if let Some(title_id) = title_id.clone() {
                    let swap_shoulders_and_triggers = app
                        .settings
                        .game_profile(&title_id)
                        .is_some_and(|profile| profile.swap_shoulders_and_triggers);

                    ui.add_space(14.0);
                    ui.separator();
                    ui.heading(
                        egui::RichText::new(i18n.text("settings-game")).color(theme.text_bright),
                    );
                    ui.colored_label(theme.text_bright, app.service.title_name_or_id(&title_id));

                    if checkbox_row(
                        ui,
                        selected_index == row_index,
                        swap_shoulders_and_triggers,
                        i18n.text("settings-swap-shoulders-triggers"),
                    ) {
                        commands.push(
                            Command::SetSwapShouldersAndTriggers {
                                title_id: title_id.clone(),
                                enabled: !swap_shoulders_and_triggers,
                            }
                            .into(),
                        );
                    }
                    row_index += 1;

                    let rear_touch_enabled = app
                        .settings
                        .game_profile(&title_id)
                        .is_none_or(|profile| profile.rear_touch_enabled);
                    if checkbox_row(
                        ui,
                        selected_index == row_index,
                        rear_touch_enabled,
                        i18n.text("settings-rear-touch-enabled"),
                    ) {
                        commands.push(
                            Command::SetRearTouchEnabled {
                                title_id: title_id.clone(),
                                enabled: !rear_touch_enabled,
                            }
                            .into(),
                        );
                    }
                    row_index += 1;

                    let front_touch_auxiliary_buttons = app
                        .settings
                        .game_profile(&title_id)
                        .is_some_and(|profile| profile.front_touch_auxiliary_buttons);
                    if checkbox_row(
                        ui,
                        selected_index == row_index,
                        front_touch_auxiliary_buttons,
                        i18n.text("settings-front-touch-auxiliary-buttons"),
                    ) {
                        commands.push(
                            Command::SetFrontTouchAuxiliaryButtons {
                                title_id:title_id.clone(),
                                enabled: !front_touch_auxiliary_buttons,
                            }
                            .into(),
                        );
                    }
                    row_index += 1;
                    let front_sticks=app.settings.game_profile(&title_id).is_some_and(|p|p.front_touch_stick_clicks);
                    if checkbox_row(ui,selected_index==row_index,front_sticks,i18n.text("settings-front-touch-stick-clicks")){
                        commands.push(Command::SetFrontTouchStickClicks{title_id,enabled:!front_sticks}.into());
                    }
                    row_index+=1;
                    if front_sticks{ui.small(i18n.text("settings-front-touch-stick-clicks-hint"));}
                }

                ui.add_space(14.0);
                ui.separator();
                ui.colored_label(
                    theme.text,
                    host_text(
                        &i18n,
                        "settings-cloud-host",
                        &app.service.api.config.cloud.host,
                    ),
                );
                ui.colored_label(
                    theme.text,
                    host_text(
                        &i18n,
                        "settings-home-host",
                        &app.service.api.config.home.host,
                    ),
                );

                ui.add_space(14.0);
                ui.separator();
                let regions = &app.service.api.config.cloud.regions;
                if regions.len() > 1 {
                    let current_host = app.settings.preferred_cloud_region.as_deref();
                    let current = current_host.and_then(|host| regions.iter().find(|r| r.host == host));
                    let label = current.map(|r| r.name.as_str())
                        .unwrap_or_else(|| "Auto");
                    let rtt = current_host.and_then(|host| app.region_ping_ms.lock().ok()
                        .and_then(|map| map.get(host).copied()));
                    let rtt_text = rtt.map(|ms| format!("  [HTTPS {ms} ms]"))
                        .unwrap_or_default();
                    ui.add_space(8.0);
                    if focus_row(ui, selected_index == row_index,
                        format!("{}: {}{} >", i18n.text("settings-cloud-region"), label, rtt_text)) {
                        let next = match current_host {
                            None => regions.first().map(|r| r.host.clone()),
                            Some(host) => regions.iter().position(|r| r.host == host)
                                .and_then(|index| regions.get(index + 1))
                                .map(|r| r.host.clone()),
                        };
                        commands.push(Command::SetCloudRegion(next).into());
                    }
                    row_index += 1;
                    ui.small(i18n.text("settings-cloud-region-hint"));
                }
                let current_profile = app.settings.stream_profile;
                let profile_label = match current_profile {
                    StreamProfile::LowLatency => i18n.text("settings-profile-low"),
                    StreamProfile::Balanced => i18n.text("settings-profile-balanced"),
                    StreamProfile::Quality => i18n.text("settings-profile-quality"),
                };
                if focus_row(ui, selected_index == row_index, format!("{}: {} >", i18n.text("settings-stream-profile"), profile_label)) {
                    let next = match current_profile {
                        StreamProfile::LowLatency => StreamProfile::Balanced,
                        StreamProfile::Balanced => StreamProfile::Quality,
                        StreamProfile::Quality => StreamProfile::LowLatency,
                    };
                    commands.push(Command::SetStreamProfile(next).into());
                }
                row_index += 1;
                ui.add_space(6.0);
                if checkbox_row(
                    ui,
                    selected_index == row_index,
                    app.settings.show_stream_debug_info,
                    i18n.text("settings-stream-debug-info"),
                ) {
                    commands.push(
                        Command::SetShowStreamDebugInfo(!app.settings.show_stream_debug_info)
                            .into(),
                    );
                }
                row_index += 1;

                ui.separator();
                let pt = app.settings.locale.as_str().starts_with("pt");
                let pages=if pt {["Resumo","Rede avançada","Vídeo e áudio","Controles","Visão técnica","Benchmark 60 s"]}else{["Summary","Advanced network","Video and audio","Input","Technical overview","60s benchmark"]};
                if focus_row(ui,selected_index==row_index,format!("{}: {} >",if pt{"Painel de diagnóstico"}else{"Diagnostic panel"},pages[app.settings.hud_page.min(5) as usize])){commands.push(Command::CycleHudPage.into());}
                row_index+=1;
                if focus_row(ui,selected_index==row_index,format!("{}: {}% >",if pt{"Opacidade do painel"}else{"Panel opacity"},app.settings.hud_opacity.clamp(40,100))){commands.push(Command::CycleHudOpacity.into());}
                row_index+=1;
                ui.small(if pt{"Recuperação adaptativa da fila de vídeo: automática."}else{"Adaptive video queue recovery: automatic."});
                ui.separator();
                ui.heading(if pt{"Laboratório AVCDEC B6"}else{"AVCDEC B6 Lab"});
                ui.small(if pt{"Decoder Public e três texturas BGR565: fixos."}else{"Public decoder and three BGR565 textures: fixed."});
                if checkbox_row(ui,selected_index==row_index,app.settings.lab_performance_clocks,if pt{"Frequências de desempenho".into()}else{"Performance clocks".into()}){commands.push(Command::ToggleLab(1).into());}row_index+=1;
                if focus_row(ui,selected_index==row_index,format!("{}: {}% >",if pt{"Ganho de áudio"}else{"Audio gain"},app.settings.lab_audio_gain_percent.clamp(100,150))){commands.push(Command::ToggleLab(2).into());}row_index+=1;
                if checkbox_row(ui,selected_index==row_index,app.settings.lab_rtp_pts,if pt{"PTS originais RTP (comparação B5)".into()}else{"Original RTP PTS (B5 comparison)".into()}){commands.push(Command::ToggleLab(3).into());}row_index+=1;
                if checkbox_row(ui,selected_index==row_index,app.settings.lab_fixed_decoder_target,if pt{"AVCDEC: destino fixo + cópia (teste)".into()}else{"AVCDEC: fixed output + copy (test)".into()}){commands.push(Command::ToggleLab(4).into());}row_index+=1;
                if checkbox_row(ui,selected_index==row_index,crate::experimental::capture_armed(),if pt{"Capturar 120 AUs da próxima sessão".into()}else{"Capture 120 AUs from next session".into()}){commands.push(Command::ToggleLab(5).into());}row_index+=1;
                ui.small(if pt{"PTS/destino aplicam na próxima inicialização do decoder. Captura opcional contém imagens do jogo, somente local; não envie conteúdo privado."}else{"PTS/output apply on next decoder init. Optional local capture contains game images; do not share private content."});
                ui.separator();
                ui.heading(if pt { "Mapeamento dos controles" } else { "Controller mapping" });
                ui.small(if pt{"Gamepad RAW: automático no Vita; SDL2 para compatibilidade."}else{"RAW gamepad: automatic on Vita; SDL2 compatibility fallback."});
                if focus_row(ui, selected_index == row_index, format!("{}: {}% >", if pt { "Zona morta (nativa)" } else { "Native stick deadzone" },app.settings.native_deadzone_percent)) {
                    commands.push(Command::CycleNativeDeadzone.into());
                }
                row_index += 1;
                let labels = crate::streaming::input::CONTROL_LABELS;
                for index in 0..16 {
                    let target = labels.get(app.settings.control_map[index] as usize).unwrap_or(&"Disabled");
                    if focus_row(ui, selected_index == row_index, format!("{} → {} >", labels[index], target)) {
                        commands.push(Command::CycleControl(index).into());
                    }
                    row_index += 1;
                }
                if focus_row(ui, selected_index == row_index, if pt { "Restaurar controles padrão" } else { "Restore default controls" }) {
                    commands.push(Command::ResetControls.into());
                }
                row_index += 1;
                ui.add_space(8.0);
                ui.small(i18n.text("settings-wifi-turbo-hint"));
                if let Some(version) = app.release_update.lock().ok().and_then(|v| v.clone()) {
                    let mut args = FluentArgs::new();
                    args.set("version", arg_string(version));
                    ui.colored_label(theme.accent, i18n.text_with("update-available", args));
                }

                ui.add_space(14.0);
                ui.separator();
                if focus_row(ui, selected_index == row_index, i18n.text("action-back")) {
                    commands.push(InputCommand::Back.into());
                }
            });
        });
    });
}

fn focus_row(ui: &mut egui::Ui, selected: bool, text: impl Into<egui::WidgetText>) -> bool {
    ui.add_sized(
        egui::vec2(ui.available_width(), 28.0),
        egui::SelectableLabel::new(selected, text),
    )
    .clicked()
}

/// A full-width focusable row with a drawn checkbox and its label side by side.
fn checkbox_row(ui: &mut egui::Ui, selected: bool, checked: bool, label: String) -> bool {
    const ROW_HEIGHT: f32 = 32.0;
    const BOX_SIZE: f32 = 18.0;

    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click(),
    );

    if ui.is_rect_visible(rect) {
        let selection = ui.visuals().selection;
        let row_fill = if selected {
            selection.bg_fill
        } else if response.hovered() {
            ui.visuals().widgets.hovered.bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 4.0, row_fill);

        let box_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 8.0 + BOX_SIZE / 2.0, rect.center().y),
            egui::vec2(BOX_SIZE, BOX_SIZE),
        );
        let accent = selection.bg_fill;
        let box_fill = if checked {
            if selected {
                egui::Color32::WHITE
            } else {
                accent
            }
        } else {
            egui::Color32::TRANSPARENT
        };
        let outline = if selected {
            egui::Color32::WHITE
        } else {
            ui.visuals().widgets.inactive.fg_stroke.color
        };
        ui.painter().rect_filled(box_rect, 3.0, box_fill);
        ui.painter().rect_stroke(
            box_rect,
            3.0,
            egui::Stroke::new(1.5, outline),
            egui::StrokeKind::Inside,
        );

        if checked {
            let check_color = if selected {
                accent
            } else {
                egui::Color32::WHITE
            };
            let check_stroke = egui::Stroke::new(2.5, check_color);
            let first = egui::pos2(box_rect.left() + 3.5, box_rect.center().y);
            let middle = egui::pos2(box_rect.left() + 7.5, box_rect.bottom() - 4.0);
            let last = egui::pos2(box_rect.right() - 3.0, box_rect.top() + 4.0);
            ui.painter().line_segment([first, middle], check_stroke);
            ui.painter().line_segment([middle, last], check_stroke);
        }

        let text_color = if selected {
            egui::Color32::WHITE
        } else {
            ui.visuals().text_color()
        };
        ui.painter().text(
            egui::pos2(box_rect.right() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(16.0),
            text_color,
        );
    }

    response.clicked()
}

fn host_text(i18n: &I18n, id: &'static str, host: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("host", arg_string(host));
    i18n.text_with(id, args)
}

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
            InputCommand::MoveLeft | InputCommand::MoveRight => {}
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
            SettingsRow::StreamDebug(enabled) => {
                return self.handle_settings_command(Command::SetShowStreamDebugInfo(!enabled));
            }
            SettingsRow::HudPage=>return self.handle_settings_command(Command::CycleHudPage),
            SettingsRow::HudOpacity=>return self.handle_settings_command(Command::CycleHudOpacity),
            SettingsRow::Lab(i)=>return self.handle_settings_command(Command::ToggleLab(*i)),
            SettingsRow::NativeDeadzone => return self.handle_settings_command(Command::CycleNativeDeadzone),
            SettingsRow::Control(index) => return self.handle_settings_command(Command::CycleControl(*index)),
            SettingsRow::ResetControls => return self.handle_settings_command(Command::ResetControls),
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
            Command::SetCloudRegion(region) => {
                let allowed = region.as_ref().is_none_or(|host| self.service.api.config.cloud
                    .regions.iter().any(|r| &r.host == host));
                if allowed {
                    self.settings.preferred_cloud_region = region.clone();
                    self.service.api.config.cloud.host = region.unwrap_or_else(||
                        self.service.api.config.cloud.default_host.clone());
                    self.settings.save();
                    self.service.refresh_xcloud_catalog_backend();
                }
            }
            Command::SetStreamProfile(profile) => {
                self.settings.stream_profile = profile;
                crate::settings::set_active_stream_profile(profile);
                self.settings.save();
            }
            Command::ToggleLab(i)=>{
                match i{1=>self.settings.lab_performance_clocks=!self.settings.lab_performance_clocks,2=>self.settings.lab_audio_gain_percent=match self.settings.lab_audio_gain_percent{100=>125,125=>150,_=>100},3=>self.settings.lab_rtp_pts=!self.settings.lab_rtp_pts,4=>self.settings.lab_fixed_decoder_target=!self.settings.lab_fixed_decoder_target,5=>crate::experimental::toggle_capture(),_=>{}}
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
