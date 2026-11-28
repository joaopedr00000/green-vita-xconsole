//! Standalone, offline AVCDEC experiment. No streaming, renderer texture handoff or account access.
use super::{DecoderConfig,VideoTextureTarget,decoder::PublicDecoder,memory::CdramBlock,lab_fixture::{Fixture,parse},lab_schedule::Mode};
use anyhow::{Result,Context};
use std::{fs::File,io::{BufWriter,Write},time::{Duration,Instant}};
use sdl2::{event::Event,pixels::Color};
use crate::shell::egui_painter::SdlEguiPainter;
const DIR:&str="ux0:data/green-vita-avc-lab";
const PATH:&str="ux0:data/green-vita-avc-lab/avcdec-lab-report-b402.txt";
const W:u32=960;const H:u32=544;
const CASES:usize=32;
const FIXTURES:[(&str,&[u8]);2]=[("single",include_bytes!("../../../lab-fixtures/single.aupack")),("multi",include_bytes!("../../../lab-fixtures/multi.aupack"))];
fn idr(name:&str,i:usize)->bool{i==0||(name=="multi"&&(i==2||i==3))}
type Canvas=sdl2::render::Canvas<sdl2::video::Window>;
fn screen(canvas:&mut Canvas,ctx:&egui::Context,painter:&mut SdlEguiPainter,title:&str,detail:&str,progress:f32)->Result<()>{
    let out=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(960.,544.))),..Default::default()},|ctx|{
        egui::CentralPanel::default().show(ctx,|ui|{
            ui.add_space(70.);
            ui.heading(egui::RichText::new("GREENVITA / AVCDEC LAB").size(36.).color(egui::Color32::from_rgb(76,220,160)));
            ui.add_space(30.);
            ui.label(egui::RichText::new(title).size(30.));
            ui.add_space(20.);
            ui.label(egui::RichText::new(detail).size(22.));
            ui.add_space(36.);
            ui.add(egui::ProgressBar::new(progress.clamp(0.,1.)).desired_width(850.).show_percentage());
            ui.add_space(25.);
            ui.label(egui::RichText::new("Offline test / no Xbox login / keep the app open").size(20.));
            ui.label(egui::RichText::new("ux0:data/green-vita-avc-lab/avcdec-lab-report-b402.txt").size(18.));
        });
    });
    let primitives=ctx.tessellate(out.shapes,out.pixels_per_point);
    canvas.set_draw_color(Color::RGB(15,20,25));canvas.clear();
    painter.prepare(canvas,[960,544],out.pixels_per_point,&primitives,&out.textures_delta)?;
    painter.draw_prepared(canvas,&out.textures_delta)?;
    canvas.present();Ok(())
}
fn abort(events:&mut sdl2::EventPump)->bool{
    events.poll_iter().any(|e|matches!(e,Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Escape),..}))
}
fn us(d:Duration)->u64{d.as_micros() as u64}
fn fingerprint(target:VideoTextureTarget,height:u32)->u64{
    // A sparse fingerprint, NOT a full checksum. No renderer reads/writes this
    // scratch target. Record separately from the decoder call time.
    let mut hash=0xcbf29ce484222325u64;
    let len=(target.pitch*height) as usize;
    for offset in (0..len).step_by(1024){
        let b=unsafe{std::ptr::read_volatile((target.ptr as *const u8).add(offset))};
        hash=(hash^u64::from(b)).wrapping_mul(0x100000001b3);
    }hash
}
fn run_case(f:&Fixture<'_>,name:&str,mode:Mode,fps:u64,ow:u32,oh:u32,events:&mut sdl2::EventPump,report:&mut BufWriter<File>,target:VideoTextureTarget)->Result<bool>{
    writeln!(report,"CASE fixture={name} input={}x{} output={ow}x{oh} refs=1 memory=PHYCONT_NC feed_fps={fps} schedule={} nominal_sps_fps=60",f.w,f.h,mode.label())?;report.flush()?;
    let config=DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:ow,output_height:oh};
    let start=Instant::now();
    let mut dec=match PublicDecoder::try_new(config,1,true){Ok(d)=>d,Err(e)=>{writeln!(report,"INIT_FAILED {e:#}")?;report.flush()?;return Ok(true);}};
    writeln!(report,"INIT_OK init_us={}",us(start.elapsed()))?;
    let mut pts=0u64;
    let mut submitted=vec![None;f.aus.len()];
    let mut ids=vec![0u64;f.aus.len()];
    let(mut matches,mut unmatched,mut empty,mut first,mut lag_sum,mut lag_max,mut age_sum)=(0u64,0u64,0u64,0u64,0u64,0u64,0u64);
    let mut calls=super::timing::CallStats::default();
    let mut rows=String::new();
    use std::fmt::Write as _;
    let mut prev=None;
    let mut sixth_empty=false;
    let mut lag_last=0u64;
    let mut after_start_empty=0u64;
    let mut failure=None;
    for (i,source) in f.aus.iter().enumerate(){
        if abort(events){writeln!(report,"ABORTED")?;report.write_all(rows.as_bytes())?;report.flush()?;return Ok(false);}
        let mut au=source.to_vec();
        let planned=mode.gap(fps,i,i>0&&idr(name,i-1));
        if let Some(p)=prev{let deadline:Instant=p+Duration::from_micros(planned);if let Some(wait)=deadline.checked_duration_since(Instant::now()){std::thread::sleep(wait);}}
        let now=Instant::now();
        let gap=prev.map_or(0,|p:Instant|us(now.saturating_duration_since(p)));prev=Some(now);
        pts+=mode.pts_step(fps,i);ids[i]=pts;submitted[i]=Some(now);
        let kind=if idr(name,i){"IDR"}else{"P"};
        let result=dec.decode(&mut au,target,pts);
        let done=Instant::now();let call=us(done.saturating_duration_since(now));
        match result{
            Ok(Some(returned))=>{
                calls.record(true,call);
                let index=ids[..=i].iter().position(|&v|v==returned);
                if let Some((j,s))=index.and_then(|j|submitted.get_mut(j).and_then(|v|v.take()).map(|s|(j,s))){
                    let lag=(i-j) as u64;let age=us(done.saturating_duration_since(s));matches+=1;
                    if first==0{first=i as u64+1;}
                    lag_sum+=lag;lag_max=lag_max.max(lag);lag_last=lag;age_sum+=age;
                    let pending=submitted.iter().filter(|x|x.is_some()).count();
                    let hash=fingerprint(target,oh);
                    let _=writeln!(rows,"AU={} kind={kind} pts={pts} returned_pts={returned} scheduled_gap_us={planned} gap_us={} call_us={} output_au={} lag={} age_us={} pending_pts={} sample_hash={hash:016x}",i+1,gap,call,j+1,lag,age,pending);
                }else{
                    unmatched+=1;let _=writeln!(rows,"AU={} kind={kind} pts={pts} scheduled_gap_us={planned} gap_us={} call_us={} unmatched_pts={returned}",i+1,gap,call);
                }
            }
            Ok(None)=>{calls.record(false,call);empty+=1;if i==5{sixth_empty=true;}if first>0{after_start_empty+=1;}let pending=submitted.iter().filter(|x|x.is_some()).count();let _=writeln!(rows,"AU={} kind={kind} pts={pts} scheduled_gap_us={planned} gap_us={} call_us={} no_output pending_pts={pending}",i+1,gap,call);}
            Err(e)=>{failure=Some(format!("{e:#}"));break;}
        }
    }
    // No speculative flush/drain; trailing unreturned pictures remain visible in the report.
    drop(dec);
    report.write_all(rows.as_bytes())?;
    if let Some(e)=failure{writeln!(report,"DECODE_FAILED {e}")?;}
    let a=&calls.picture;let b=&calls.empty;
    writeln!(report,"SUMMARY matched={matches} unmatched={unmatched} empty={empty} sixth_empty={sixth_empty} empty_after_first_output={after_start_empty} lag_last={lag_last} first_output_au={first} lag_x100={} lag_max={lag_max} age_avg_us={} pending_end={} picture_n={} picture_avg_us={} picture_max_us={} picture_over_16ms={} empty_n={} empty_avg_us={} empty_max_us={} empty_over_16ms={}",lag_sum*100/matches.max(1),age_sum/matches.max(1),submitted.iter().filter(|x|x.is_some()).count(),a.n,a.avg(),a.max,a.slow,b.n,b.avg(),b.max,b.slow)?;
    report.flush()?;Ok(true)
}
pub(crate) fn run()->Result<()>{
    std::fs::create_dir_all(DIR)?;
    let _=std::fs::remove_file(PATH);
    let mut report=BufWriter::new(File::create(PATH)?);
    writeln!(report,"GreenVita AVCDEC Offline Lab / build 402 / 32 cases / no network")?;
    let _clocks=crate::experimental::PerformanceMode::engage();
    #[cfg(target_os="vita")]{
        use vitasdk_sys::*;
        let c=unsafe{[scePowerGetArmClockFrequency(),scePowerGetBusClockFrequency(),scePowerGetGpuClockFrequency(),scePowerGetGpuXbarClockFrequency()]};
        writeln!(report,"CLOCKS arm={} bus={} gpu={} xbar={}",c[0],c[1],c[2],c[3])?;
    }
    report.flush()?;
    let sdl=sdl2::init().map_err(anyhow::Error::msg)?;
    let video=sdl.video().map_err(anyhow::Error::msg)?;
    let window=video.window("GreenVita AVCDEC Lab",W,H).position_centered().build().context("lab window")?;
    let mut canvas=window.into_canvas().accelerated().build().map_err(anyhow::Error::msg)?;
    let mut events=sdl.event_pump().map_err(anyhow::Error::msg)?;
    let ctx=egui::Context::default();let mut painter=SdlEguiPainter::default();
    let scratch=CdramBlock::allocate("avc_lab_output",1280*720*2).context("720p CDRAM scratch allocation")?;
    writeln!(report,"OUTPUT_SCRATCH CDRAM capacity={}",scratch.capacity())?;report.flush()?;
    let mut case=0;
    for (name,data) in FIXTURES{
        let f=parse(data).map_err(anyhow::Error::msg)?;
        // Native output first; 544p output is only an experimental control.
        for (ow,oh) in [(1280,720),(960,544)]{
            let target=VideoTextureTarget{ptr:scratch.ptr as usize,pitch:ow*2,capacity:scratch.capacity()};
            for (fps,mode) in [(60,Mode::Nominal),(60,Mode::B5),(60,Mode::PostIdr),(30,Mode::Nominal),(30,Mode::B5),(30,Mode::PostIdr),(60,Mode::Burst),(60,Mode::Transition)]{
                unsafe{std::ptr::write_bytes(scratch.ptr,0,(ow*oh*2) as usize);}
                case+=1;
                screen(&mut canvas,&ctx,&mut painter,&format!("Test {case} / {CASES}"),&format!("{name} | {ow}x{oh} | {fps} FPS | {}",mode.label()),(case-1) as f32/CASES as f32)?;
                if !run_case(&f,name,mode,fps,ow,oh,&mut events,&mut report,target)?{return Ok(());}
            }
        }
    }
    writeln!(report,"COMPLETE cases={case}")?;report.flush()?;
    screen(&mut canvas,&ctx,&mut painter,"TESTS COMPLETE","Report saved. Return to LiveArea with the PS button.",1.)?;
    while !abort(&mut events){std::thread::sleep(Duration::from_millis(100));}
    Ok(())
}
