#!/usr/bin/env python3
from pathlib import Path
import sys, subprocess, shutil
root=Path(sys.argv[1]).resolve()
modern=Path(sys.argv[2]).resolve()
assert subprocess.check_output(["git","-C",str(root),"rev-parse","HEAD"],text=True).strip()=="ae2625d295b4fba005a769b1309fd70dcd6cb63f"
def patch(p,a,b):
    path=root/p
    s=path.read_text()
    if s.count(a)!=1: raise RuntimeError(f"{p}: expected one anchor, got {s.count(a)}: {a[:80]}")
    path.write_text(s.replace(a,b))
for p in (root/"src").rglob("*.rs"):
    s=p.read_text()
    n=s.replace("ux0:data/xcloud-rust","ux0:data/green-vita/legacy").replace("ux0:/data/xcloud-rust","ux0:/data/green-vita/legacy").replace("ux0:data/gv-original","ux0:data/green-vita/legacy").replace("ux0:/data/gv-original","ux0:/data/green-vita/legacy")
    if s!=n:p.write_text(n)
patch("src/api_xbox/auth.rs","const TOKEN_KEY_OFFSET: i64 = 0;","const TOKEN_KEY_OFFSET: i64 = 128;")
for name in ["legacy.rs","favorites.rs","storage_migration.rs"]:
    shutil.copyfile(modern/"src"/name,root/"src"/name)
shutil.copyfile(modern/"compat/legacy_telemetry.rs",root/"src/legacy_telemetry.rs")
shutil.copyfile(modern/"src/app/ui/screens/title_list.rs",root/"src/app/ui/screens/title_list.rs")
patch("src/main.rs","mod streaming;","mod streaming;\nmod legacy;\nmod favorites;\nmod legacy_telemetry;\nmod storage_migration;")
patch("src/main.rs","fn main() -> anyhow::Result<()> {\n    let _app_util","fn main()->anyhow::Result<()>{\n    storage_migration::startup()?;\n    legacy_telemetry::init();\n    let result=run_app();\n    if legacy::requested(){legacy::finish().map_err(anyhow::Error::msg)?;}\n    result\n}\nfn run_app()->anyhow::Result<()>{\n    let _app_util")
patch("src/app/mod.rs","    pub(crate) title_search_query: String,","    pub(crate) title_search_query: String,\n    pub(crate) favorites_only:bool,\n    pub(crate) favorites:std::collections::BTreeSet<String>,\n    pub(crate) settings_category:u8,\n    pub(crate) legacy_confirm:bool,\n    pub(crate) legacy_yes:bool,\n    pub(crate) legacy_status:String,")
patch("src/app/mod.rs","            title_search_query: String::new(),","            title_search_query: String::new(),\n            favorites_only:false,favorites:crate::favorites::load(),settings_category:0,legacy_confirm:false,legacy_yes:false,legacy_status:String::new(),")
patch("src/app/command.rs","        let return_to = std::mem::replace(&mut self.state, AppState::ModeSelect { selected: 0 });","        self.settings_category=0;self.legacy_confirm=false;self.legacy_status.clear();\n        let return_to = std::mem::replace(&mut self.state, AppState::ModeSelect { selected: 0 });")
patch("src/settings.rs","impl Settings {","pub(crate) fn control_profile_key(title_id: Option<&str>) -> &str {\n    title_id.unwrap_or(\"__greenvita_xhome__\")\n}\n\nimpl Settings {")
p=root/"src/app/ui/screens/settings.rs"
s=p.read_text()
anchor="    if let Some(title_id) = title_id.clone() {"
assert s.count(anchor)==2
s=s.replace(anchor,"    {\n        let title_id = crate::settings::control_profile_key(title_id.as_deref()).to_owned();",1)
s=s.replace("    SetShowStreamDebugInfo(bool),\n}","    SetShowStreamDebugInfo(bool),\n    SetCategory(u8),\n    SelectRow(usize),\n    Legacy,\n    ConfirmMode(bool),\n}")
s=s.replace("    StreamDebug(bool),\n    Back,","    StreamDebug(bool),\n    Legacy,\n    Back,")
s=s.replace("    rows.push(SettingsRow::Back);\n    rows","    rows.push(SettingsRow::Legacy);\n    rows.push(SettingsRow::Back);\n    rows.into_iter().filter(|r|matches!(r,SettingsRow::Back)||match r{SettingsRow::LocaleToggle|SettingsRow::LocaleOption(_)=>0,SettingsRow::Legacy=>1,SettingsRow::GameSwap{..}|SettingsRow::GameRearTouch{..}|SettingsRow::GameFrontTouchAuxiliary{..}=>3,SettingsRow::StreamDebug(_)=>6,SettingsRow::Back=>7}==app.settings_category).collect()")
modern_ui=(modern/"src/app/ui/screens/settings.rs").read_text()
start=modern_ui.index("pub(crate) fn show(")
end=modern_ui.index("fn row_label",start)
ui=modern_ui[start:end]
ui=ui.replace("720p · Cadência adaptativa automática","Motor original 0.1.8 · parâmetros originais").replace("720p · Automatic adaptive cadence","Original 0.1.8 engine · original parameters")
ui=ui.replace('if app.settings_category==4{ui.small(if pt{"Sincronização extrema: automática"}else{"Extreme synchronization: automatic"});}', 'if app.settings_category==4{ui.small(if pt{"Desempenho original (sem otimizações do fork)"}else{"Original performance (without fork optimizations)"});}')
ui=ui.replace('if app.settings_category==3{ui.small(if pt{"Gamepad RAW: automático"}else{"RAW gamepad: automatic"});}', 'if app.settings_category==3{ui.small(if pt{"Controles originais"}else{"Original controls"});}')
a=ui.index("                if app.settings_category==5{")
b=ui.index("                if app.settings_category==7",a)
ui=ui[:a]+'                if app.settings_category==5{ui.small(if pt{"Volte ao modo moderno para atualizar."}else{"Return to modern mode to update."});}\n'+ui[b:]
ui=ui.replace('env!("CARGO_PKG_VERSION")','"0.3.8 Beta 5 · Legacy 0.1.8"')
ui=ui.replace("Modo Moderno · original 0.1.8 incluído no mesmo VPK. Encerre o jogo antes de reiniciar.","Modo Legacy · GreenVita original 0.1.8. Desative a opção para retornar ao Moderno.").replace("Modern mode · original 0.1.8 bundled in the same VPK. End the stream before restarting.","Legacy mode · original GreenVita 0.1.8. Turn off to return to Modern.")
ui=ui.replace('                if app.settings_category==6{ui.small(i18n.text("settings-wifi-turbo-hint"));}','')
labels='''fn row_label(app:&App,i18n:&I18n,row:&SettingsRow,pt:bool)->String{
    let state=|v:bool|if pt{if v{"Ativado"}else{"Desativado"}}else{if v{"On"}else{"Off"}};
    match row{
        SettingsRow::LocaleToggle=>format!("{}: {} ›",i18n.text("settings-locale"),app.settings.locale.label()),
        SettingsRow::LocaleOption(l)=>format!("{} {}",if *l==app.settings.locale{"✓"}else{""},l.label()),
        SettingsRow::GameSwap{enabled,..}=>format!("{}: {}",i18n.text("settings-swap-shoulders-triggers"),state(*enabled)),
        SettingsRow::GameRearTouch{enabled,..}=>format!("{}: {}",i18n.text("settings-rear-touch-enabled"),state(*enabled)),
        SettingsRow::GameFrontTouchAuxiliary{enabled,..}=>format!("{}: {}",i18n.text("settings-front-touch-auxiliary-buttons"),state(*enabled)),
        SettingsRow::StreamDebug(v)=>format!("{}: {}",i18n.text("settings-stream-debug-info"),state(*v)),
        SettingsRow::Legacy=>if pt{"Usar versão antiga do streaming: Sim"}else{"Use old streaming version: On"}.into(),
        SettingsRow::Back=>i18n.text("action-back"),
    }
}
fn host_text(i18n:&I18n,id:&'static str,host:&str)->String{let mut args=FluentArgs::new();args.set("host",arg_string(host));i18n.text_with(id,args)}
'''
s=s[:s.index("pub(crate) fn show(")]+ui+labels+s[s.index("impl App {"):]
s=s.replace("        let rows = settings_rows(self);\n        match command {","        if self.legacy_confirm{match command{InputCommand::MoveLeft|InputCommand::MoveRight=>self.legacy_yes=!self.legacy_yes,InputCommand::Confirm=>return self.handle_settings_command(Command::ConfirmMode(self.legacy_yes)),InputCommand::Back=>return self.handle_settings_command(Command::ConfirmMode(false)),_=>{}}return Ok(());}\n        let rows = settings_rows(self);\n        match command {")
s=s.replace("            InputCommand::MoveLeft | InputCommand::MoveRight => {}","            InputCommand::MoveLeft | InputCommand::MoveRight => {let next=if command==InputCommand::MoveLeft{(self.settings_category+7)%8}else{(self.settings_category+1)%8};self.handle_settings_command(Command::SetCategory(next))?;}")
s=s.replace("            SettingsRow::Back => {}","            SettingsRow::Legacy=>return self.handle_settings_command(Command::Legacy),\n            SettingsRow::Back => {}")
a=modern_ui.index("            Command::SetCategory(category)=>")
b=modern_ui.index("            Command::ToggleLocaleExpanded",a)
s=s.replace("        match command {\n            Command::ToggleLocaleExpanded","        match command {\n"+modern_ui[a:b]+"            Command::ToggleLocaleExpanded")
p.write_text(s)
shell=(modern/"src/shell/mod.rs").read_text()
line=next(l for l in shell.splitlines() if "Command::ToggleFavorite.into()" in l)
patch("src/shell/mod.rs","            if let Some(egui_event) = map_pointer_event(",line+"\n            if let Some(egui_event) = map_pointer_event(")
patch("src/shell/mod.rs","    loop {\n        let loop_started_at","    crate::legacy::ready();\n    loop {\n        if crate::legacy::requested(){return Ok(());}\n        let loop_started_at")
patch("src/shell/mod.rs","        app.tick().await?;","        if crate::legacy::requested(){return Ok(());}\n        app.tick().await?;")
patch("src/shell/mod.rs","        surface.draw_scene(matches!(&app.state, AppState::Streaming(_)))?;","        if crate::legacy::requested(){return Ok(());}\n        surface.draw_scene(matches!(&app.state, AppState::Streaming(_)))?;\n        if let Some(s)=app.state.streaming(){if !s.paused{crate::legacy_telemetry::sample(s.video_size());}}")
p=root/"src/app/stream_session/session.rs"
s=p.read_text()
assert s.count("self\n            .title_id\n            .as_deref()\n            .and_then(|title_id| settings.game_profile(title_id))")==1
assert s.count("self.title_id\n            .as_deref()\n            .and_then(|title_id| settings.game_profile(title_id))")==2
s=s.replace("self\n            .title_id\n            .as_deref()\n            .and_then(|title_id| settings.game_profile(title_id))","settings.game_profile(crate::settings::control_profile_key(self.title_id.as_deref()))").replace("self.title_id\n            .as_deref()\n            .and_then(|title_id| settings.game_profile(title_id))","settings.game_profile(crate::settings::control_profile_key(self.title_id.as_deref()))")
p.write_text(s)
patch("src/app/stream_session/session.rs","        let backend = PlaybackBackend::start_xbox(stream)?;","        crate::legacy_telemetry::begin();\n        let backend = PlaybackBackend::start_xbox(stream)?;")
patch("src/app/stream_session/session.rs","    pub(super) async fn stop(self) -> Result<()> {","    pub(super) async fn stop(self) -> Result<()> {\n        crate::legacy_telemetry::end();")
patch("src/streaming/video/worker.rs","    metrics::METRICS.decode_us.store(\n        decode_started_at.elapsed().as_micros() as u64,\n        Ordering::Relaxed,\n    );","    let measured_us=decode_started_at.elapsed().as_micros() as u64;\n    metrics::METRICS.decode_us.store(measured_us,Ordering::Relaxed);\n    crate::legacy_telemetry::call(measured_us,matches!(&decode_result,Ok(Ok(true))),matches!(&decode_result,Ok(Err(_))|Err(_)));")
patch("src/shell/surface.rs","        self.last_frame_id = frame_id;\n        Ok(())","        self.last_frame_id = frame_id;\n        crate::legacy_telemetry::claimed();\n        Ok(())")
patch("src/api/streaming/rtc/rtp.rs","        if let Some(duration) = stats.source_frame_duration_us {","        if let Some(duration) = stats.source_frame_duration_us {\n            crate::legacy_telemetry::period(duration);")
for p in (root/"src").rglob("*.rs"):
    if p.name=="storage_migration.rs": continue
    s=p.read_text()
    if any(old in s for old in ("ux0:data/xcloud-rust","ux0:/data/xcloud-rust","ux0:data/gv-original","ux0:/data/gv-original")): raise RuntimeError(f"old storage reference: {p}")
subprocess.run(["git","-C",str(root),"diff","--check"],check=True)
