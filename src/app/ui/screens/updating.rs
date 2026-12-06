//! Fullscreen update feedback matching the existing GreenVita loading screen.
use crate::app::ui::theme::Theme;
use crate::updates::{Phase,Report};
use crate::{App,AppCommand};
use super::settings::Command;

pub(crate) fn show(ctx:&egui::Context,app:&App,report:&Report,commands:&mut Vec<AppCommand>){
    let theme=Theme::dark();
    let pt=app.settings.locale.as_str().starts_with("pt");
    let (title,stage)=if pt{
        ("Aguarde",match report.phase{
            Phase::Downloading=>"Baixando atualização...",
            Phase::Preparing=>"Verificando e preparando a instalação...",
            Phase::Ready=>"Atualização verificada. Reiniciando para instalar...",
            _=>"Preparando atualização...",
        })
    }else{
        ("Please wait",match report.phase{
            Phase::Downloading=>"Downloading update...",
            Phase::Preparing=>"Verifying and preparing installation...",
            Phase::Ready=>"Update verified. Restarting to install...",
            _=>"Preparing update...",
        })
    };
    let mut frame=egui::Frame::central_panel(&ctx.style());
    frame.fill=theme.background;
    egui::CentralPanel::default().frame(frame).show(ctx,|ui|{
        ui.vertical_centered(|ui|{
            let height=ui.available_height();
            ui.add_space(((height-222.0)/2.0).max(0.0));
            ui.add(egui::Spinner::new().size(48.0));
            ui.add_space(20.0);
            ui.label(egui::RichText::new(title).size(24.0).color(theme.text_bright));
            ui.add_space(8.0);
            ui.label(egui::RichText::new(stage).size(16.0).color(theme.text));
            if !report.tag.is_empty(){ui.small(&report.tag);}
            if report.phase==Phase::Downloading{
                ui.add_space(10.0);
                ui.add(egui::ProgressBar::new(f32::from(report.progress.min(100))/100.0).desired_width(240.0).fill(theme.accent).show_percentage());
            }
            ui.add_space(16.0);
            ui.small(if pt{"Não desligue o console."}else{"Do not turn off the console."});
            if app.updater.cancelled(){
                ui.small(if pt{"Cancelando com segurança..."}else{"Cancelling safely..."});
            }else if report.phase!=Phase::Ready{
                ui.add_space(8.0);
                if ui.button(if pt{"Cancelar (O)"}else{"Cancel (O)"}).clicked(){
                    commands.push(Command::CancelUpdate.into());
                }
            }
        });
    });
    ctx.request_repaint();
}
