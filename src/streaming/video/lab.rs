//! Standalone, offline AVCDEC experiment. No streaming, renderer texture handoff or account access.
use super::{DecoderConfig,VideoTextureTarget,lab_legacy::LegacyDecoder,lab_modern::ModernDecoder,memory::CdramBlock,lab_fixture::{Fixture,parse}};
use anyhow::{Result,Context};
use std::{fs::File,io::{BufWriter,Write},time::{Duration,Instant}};
use sdl2::{event::Event,pixels::Color};
use crate::shell::egui_painter::SdlEguiPainter;
const DIR:&str="ux0:data/green-vita-avc-lab";
const PATH:&str="ux0:data/green-vita-avc-lab/avcdec-lab-report-b403.txt";
const W:u32=960;const H:u32=544;
const FIXTURES:[(&str,&[u8]);2]=[("single",include_bytes!("../../../lab-fixtures/single.aupack")),("multi",include_bytes!("../../../lab-fixtures/multi.aupack"))];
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
            ui.label(egui::RichText::new("ux0:data/green-vita-avc-lab/avcdec-lab-report-b403.txt").size(18.));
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

#[derive(Clone,Copy)]
struct Profile{label:&'static str,legacy:bool,phy:bool,sentinel:bool,w:u32,h:u32,paced:bool}
const PROFILES:[Profile;8]=[
    Profile{label:"LEGACY_018",legacy:true,phy:false,sentinel:true,w:960,h:544,paced:false},
    Profile{label:"MODERN_035",legacy:false,phy:true,sentinel:false,w:1280,h:720,paced:false},
    Profile{label:"MODERN_544",legacy:false,phy:true,sentinel:false,w:960,h:544,paced:false},
    Profile{label:"MODERN_544_CDRAM",legacy:false,phy:false,sentinel:false,w:960,h:544,paced:false},
    Profile{label:"MODERN_544_CDRAM_SENTINEL",legacy:false,phy:false,sentinel:true,w:960,h:544,paced:false},
    Profile{label:"MODERN_544_PHY_SENTINEL",legacy:false,phy:true,sentinel:true,w:960,h:544,paced:false},
    Profile{label:"MODERN_035_PACED",legacy:false,phy:true,sentinel:false,w:1280,h:720,paced:true},
    Profile{label:"MODERN_544_PACED",legacy:false,phy:true,sentinel:false,w:960,h:544,paced:true},
];
enum Decoder{Legacy(LegacyDecoder),Modern(ModernDecoder)}
impl Decoder{
    fn new(p:Profile,c:DecoderConfig)->Result<Self>{
        if p.legacy{Ok(Self::Legacy(LegacyDecoder::new(c)?))}
        else{Ok(Self::Modern(ModernDecoder::try_new(c,1,p.phy)?))}
    }
    fn decode(&mut self,au:&mut Vec<u8>,target:VideoTextureTarget,stamp:u64)->Result<Option<u64>>{
        match self{
            // Keep initialized backing tail for safety but pass original AU size and
            // original sentinel API unchanged. Padding preparation is not timed here.
            Self::Legacy(d)=>{let len=au.len()-64;Ok(d.decode(&au[..len],target)?.then_some(u64::MAX))}
            Self::Modern(d)=>d.decode(au,target,stamp),
        }
    }
}
#[derive(Clone,Copy)]
enum Schedule{Nominal,Burst,Recorded}
impl Schedule{fn label(self)->&'static str{match self{Self::Nominal=>"NOMINAL",Self::Burst=>"BURST",Self::Recorded=>"RECORDED"}}}
fn planned_gap(s:Schedule,fps:u64,i:usize,recorded:Option<&[u64]>)->u64{
    if i==0{return 0;}
    let p=if fps==60{16_667}else{33_333};
    match s{Schedule::Nominal=>p,Schedule::Burst=>if i%2==1{4_000}else{p*2-4_000},Schedule::Recorded=>recorded.expect("recorded case")[i]}
}
fn floor(fps:u64,i:usize)->u64{
    let p=if fps==60{16_667}else{33_333};
    match i{0=>0,1=>p.max(20_000),2..=15=>p,_=>p*9/10}
}
fn wait_until(deadline:Instant){if let Some(d)=deadline.checked_duration_since(Instant::now()){std::thread::sleep(d);}}
fn percentile(v:&mut Vec<u64>,q:usize)->u64{
    if v.is_empty(){return 0;}v.sort_unstable();v[((v.len()*q).div_ceil(100)).saturating_sub(1).min(v.len()-1)]
}
fn run_case(f:&Fixture<'_>,name:&str,p:Profile,s:Schedule,fps:u64,recorded:Option<(&[u64],&[u64])>,events:&mut sdl2::EventPump,report:&mut BufWriter<File>,target:VideoTextureTarget)->Result<bool>{
    writeln!(report,"CASE fixture={name} profile={} input={}x{} output={}x{} memory={} refs=1 feed_fps={fps} schedule={} paced={} identity={} scratch_slots=1",p.label,f.w,f.h,p.w,p.h,if p.phy{"PHYCONT_NC"}else{"CDRAM"},s.label(),p.paced,if p.sentinel{"SENTINEL_HASH_ONLY"}else{"EXACT_PTS"})?;report.flush()?;
    let config=DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:p.w,output_height:p.h};
    let start=Instant::now();
    let mut dec=match Decoder::new(p,config){Ok(d)=>d,Err(e)=>{writeln!(report,"INIT_FAILED {e:#}")?;report.flush()?;return Ok(true);}};
    writeln!(report,"INIT_OK init_us={}",us(start.elapsed()))?;report.flush()?;
    let mut pts=vec![0u64;f.aus.len()];
    let mut submits=vec![None;f.aus.len()];
    let mut ages=Vec::new();let mut calls=Vec::new();let mut picture_calls=Vec::new();
    let(mut outputs,mut matches,mut unmatched,mut empty,mut first,mut after_start_empty,mut lag_max,mut lag_last)=(0u64,0u64,0u64,0u64,0u64,0u64,0u64,0u64);
    let mut rows=String::new();use std::fmt::Write as _;
    let mut prev=None;let mut arrival=Instant::now();let mut first_at=None;let mut last_at=None;
    let mut stamp=0u64;let mut failed=false;
    for(i,source)in f.aus.iter().enumerate(){
        if abort(events){report.write_all(rows.as_bytes())?;writeln!(report,"ABORTED")?;report.flush()?;return Ok(false);}
        // Preallocate equal initialized backing tail. Modern still executes its actual
        // pad_access_unit inside the measured call.
        let mut au=Vec::with_capacity(source.len()+64);au.extend_from_slice(source);
        if p.legacy{au.resize(source.len()+64,0);}
        let planned=planned_gap(s,fps,i,recorded.map(|v|v.0));
        arrival+=Duration::from_micros(planned);
        wait_until(arrival);
        if p.paced{if let Some(t)=prev{wait_until(t+Duration::from_micros(floor(fps,i)));}}
        let now=Instant::now();
        let gap=prev.map_or(0,|t:Instant|us(now.saturating_duration_since(t)));prev=Some(now);first_at.get_or_insert(now);last_at=Some(now);
        stamp=if matches!(s,Schedule::Recorded){recorded.expect("recorded case").1[i]}else{stamp+90_000/fps};
        pts[i]=stamp;submits[i]=Some(now);
        let returned=dec.decode(&mut au,target,if p.sentinel{u64::MAX}else{stamp});
        let done=Instant::now();let call=us(done.saturating_duration_since(now));calls.push(call);
        let kind=if super::lab_capture::has_idr(source){"IDR"}else{"P"};
        match returned{
            Ok(Some(id))=>{
                outputs+=1;picture_calls.push(call);if first==0{first=i as u64+1;}
                let hash=fingerprint(target,p.h);
                if p.sentinel{
                    let _=writeln!(rows,"AU={} kind={kind} bytes={} scheduled_gap_us={planned} gap_us={gap} call_us={call} output_seq={outputs} returned_pts={id} output_au=NA age_us=NA sample_hash={hash:016x}",i+1,source.len());
                }else if let Some((j,t))=pts[..=i].iter().position(|&v|v==id).and_then(|j|submits[j].take().map(|t|(j,t))){
                    let lag=(i-j) as u64;let age=us(done.saturating_duration_since(t));matches+=1;ages.push(age);lag_max=lag_max.max(lag);lag_last=lag;
                    let _=writeln!(rows,"AU={} kind={kind} bytes={} pts={stamp} returned_pts={id} scheduled_gap_us={planned} gap_us={gap} call_us={call} output_seq={outputs} output_au={} lag={lag} age_us={age} sample_hash={hash:016x}",i+1,source.len(),j+1);
                }else{unmatched+=1;let _=writeln!(rows,"AU={} kind={kind} gap_us={gap} call_us={call} unmatched_pts={id} sample_hash={hash:016x}",i+1);}
            }
            Ok(None)=>{empty+=1;if first!=0{after_start_empty+=1;}let _=writeln!(rows,"AU={} kind={kind} bytes={} scheduled_gap_us={planned} gap_us={gap} call_us={call} no_output",i+1,source.len());}
            Err(e)=>{let _=writeln!(rows,"AU={} DECODE_FAILED {e:#}",i+1);failed=true;break;}
        }
    }
    // No flush, no output-picture identity inferred from ordinal.
    drop(dec);
    report.write_all(rows.as_bytes())?;
    let elapsed=first_at.zip(last_at).map_or(0,|(a,b)|us(b.saturating_duration_since(a)));
    let submitted=calls.len() as u64;
    let total=calls.iter().sum::<u64>();let pic_total=picture_calls.iter().sum::<u64>();let age_total=ages.iter().sum::<u64>();
    let call95=percentile(&mut calls,95);let age95=percentile(&mut ages,95);
    writeln!(report,"SUMMARY failed={failed} submitted={submitted} outputs={outputs} empty={empty} empty_after_first={after_start_empty} first_output_au={first} unreturned_count={} matched={matches} unmatched={unmatched} elapsed_us={elapsed} feed_fps_x100={} call_avg_us={} call_p95_us={call95} picture_avg_us={} age_avg_us={} age_p95_us={} lag_last={} lag_max={}",submitted.saturating_sub(outputs),submitted.saturating_sub(1)*100_000_000/elapsed.max(1),total/submitted.max(1),pic_total/outputs.max(1),if p.sentinel{"NA".into()}else{(age_total/matches.max(1)).to_string()},if p.sentinel{"NA".into()}else{age95.to_string()},if p.sentinel{"NA".into()}else{lag_last.to_string()},if p.sentinel{"NA".into()}else{lag_max.to_string()})?;
    report.flush()?;Ok(true)
}
pub(crate) fn run()->Result<()>{
    std::fs::create_dir_all(DIR)?;
    let _=std::fs::remove_file(PATH);
    let mut report=BufWriter::new(File::create(PATH)?);
    writeln!(report,"GreenVita AVCDEC Offline Lab / build 403 / LEGACY ae2625d295b4fba005a769b1309fd70dcd6cb63f / MODERN 35984d23ae6a30b723db4807041ebf48c09c7092 / no network / scratch-only")?;
    writeln!(report,"Sentinel identity unverified; compare sparse hashes against same-size exact-PTS reference. No GPU handoff, input, audio or network test. Legacy backing tail initialized for safety; compressed length unchanged.")?;
    let _clocks=crate::experimental::PerformanceMode::engage();
    #[cfg(target_os="vita")]{use vitasdk_sys::*;let c=unsafe{[scePowerGetArmClockFrequency(),scePowerGetBusClockFrequency(),scePowerGetGpuClockFrequency(),scePowerGetGpuXbarClockFrequency()]};writeln!(report,"CLOCKS arm={} bus={} gpu={} xbar={}",c[0],c[1],c[2],c[3])?;}
    // Scratch allocated before SDL; reserve legacy decoder CDRAM before renderer
    // initialization, matching upstream's startup ordering.
    let scratch=CdramBlock::allocate("avc_lab_output",1280*720*2).context("720p CDRAM scratch allocation")?;
    super::memory::reserve_decoder_cdram();
    writeln!(report,"OUTPUT_SCRATCH CDRAM capacity={}",scratch.capacity())?;report.flush()?;
    let sdl=sdl2::init().map_err(anyhow::Error::msg)?;
    let video=sdl.video().map_err(anyhow::Error::msg)?;
    let window=video.window("GreenVita AVCDEC Lab",W,H).position_centered().build().context("lab window")?;
    let mut canvas=window.into_canvas().accelerated().build().map_err(anyhow::Error::msg)?;
    let mut events=sdl.event_pump().map_err(anyhow::Error::msg)?;
    let ctx=egui::Context::default();let mut painter=SdlEguiPainter::default();
    let captured=super::lab_capture::load();
    let capture=match &captured{Ok(data)=>match super::lab_capture::parse(data){Ok(c)=>{writeln!(report,"LOCAL_CAPTURE validated bytes={} aus={}",data.len(),c.fixture.aus.len())?;Some(c)},Err(e)=>{writeln!(report,"LOCAL_CAPTURE skipped: {e:#}")?;None}},Err(e)=>{writeln!(report,"LOCAL_CAPTURE unavailable: {e:#}")?;None}};
    let mut fixtures=Vec::new();for(name,data)in FIXTURES{fixtures.push((name,parse(data).map_err(anyhow::Error::msg)?,None));}
    if let Some(c)=&capture{fixtures.push(("xbox-local",Fixture{w:c.fixture.w,h:c.fixture.h,aus:c.fixture.aus.clone()},Some((c.gaps.as_slice(),c.pts.as_slice()))));}
    let cases=fixtures.len()*PROFILES.len()*4+if capture.is_some(){PROFILES.len()}else{0};
    writeln!(report,"CASES_PLANNED {cases}")?;report.flush()?;
    let mut case=0;
    for(name,f,recorded)in fixtures{
        let mut schedules=vec![(60,Schedule::Nominal),(30,Schedule::Nominal),(60,Schedule::Burst),(30,Schedule::Burst)];
        if recorded.is_some(){schedules.push((60,Schedule::Recorded));}
        for(fps,s)in schedules{
            // Interleave comparable profiles within each schedule.
            for p in PROFILES{
                let target=VideoTextureTarget{ptr:scratch.ptr as usize,pitch:p.w*2,capacity:scratch.capacity()};
                unsafe{std::ptr::write_bytes(scratch.ptr,0,(p.w*p.h*2)as usize);}
                case+=1;screen(&mut canvas,&ctx,&mut painter,&format!("Test {case} / {cases}"),&format!("{name} | {} | {fps} FPS | {}",p.label,s.label()),(case-1)as f32/cases as f32)?;
                if !run_case(&f,name,p,s,fps,recorded,&mut events,&mut report,target)?{return Ok(());}
            }
        }
    }
    super::memory::release_reserved_decoder_cdram();
    writeln!(report,"COMPLETE cases={case}")?;report.flush()?;
    screen(&mut canvas,&ctx,&mut painter,"TESTS COMPLETE","Report saved. Return to LiveArea with the PS button.",1.)?;
    while !abort(&mut events){std::thread::sleep(Duration::from_millis(100));}Ok(())
}
