//! Standalone, offline AVCDEC experiment. No streaming, renderer texture handoff or account access.
use super::{DecoderConfig,VideoTextureTarget,lab_modern::ModernDecoder,memory::CdramBlock,lab_fixture::{Fixture,parse}};
use anyhow::{Result,Context};
use std::{fs::File,io::{BufWriter,Write},time::{Duration,Instant}};
use sdl2::{event::Event,pixels::Color};
use crate::shell::egui_painter::SdlEguiPainter;
const DIR:&str="ux0:data/green-vita-avc-lab";
const PATH:&str="ux0:data/green-vita-avc-lab/avcdec-lab-report-b406.txt";
const W:u32=960;const H:u32=544;
const FIXTURES:[(&str,&[u8]);4]=[("single",include_bytes!("../../../lab-fixtures/single.aupack")),("multi",include_bytes!("../../../lab-fixtures/multi.aupack")),("small",include_bytes!("../../../lab-fixtures/small.aupack")),("small_weighted_off",include_bytes!("../../../lab-fixtures/small_weighted_off.aupack"))];
use super::lab_transform::{Aud,Payload,prepare,VARIANTS};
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
            ui.label(egui::RichText::new("ux0:data/green-vita-avc-lab/avcdec-lab-report-b406.txt").size(18.));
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


#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Schedule{Nominal,Burst,Recorded,StartupSlow,Alternating}
impl Schedule{fn label(self)->&'static str{match self{Self::Nominal=>"NOMINAL",Self::Burst=>"BURST",Self::Recorded=>"RECORDED",Self::StartupSlow=>"STARTUP_SLOW",Self::Alternating=>"ALTERNATING"}}}
#[derive(Clone,Copy)]
struct Case{label:&'static str,aud:Aud,payload:Payload,pad:usize,schedule:Schedule,paced:bool,quality:bool,fps:u64,floor_pct:u64}
fn case(label:&'static str,aud:Aud,payload:Payload,schedule:Schedule,paced:bool,fps:u64)->Case{Case{label,aud,payload,pad:64,schedule,paced,quality:false,fps,floor_pct:90}}
fn cases(name:&str,real:bool)->Vec<Case>{
    let mut v=Vec::new();
    let primary=real||name=="small";
    // Full nominal matrix on real capture and the small-AU synthetic reproducer;
    // other synthetic fixtures are focused controls, not redundant sweeps.
    for fps in [60,30]{
        v.push(case("BASE",Aud::Original,Payload::Original,Schedule::Nominal,false,fps));
        v.push(case("AUD",Aud::Insert,Payload::Original,Schedule::Nominal,false,fps));
        for &(label,aud,payload) in &VARIANTS{
            if primary||matches!(label,"F512"|"F2048"|"F8192"|"AUD_F2048"|"PREFIX4"){
                v.push(case(label,aud,payload,Schedule::Nominal,false,fps));
            }
        }
        if primary{
            for (label,schedule,paced,pct) in [("BURST",Schedule::Burst,false,90),("BURST_P80",Schedule::Burst,true,80),("BURST_P90",Schedule::Burst,true,90),("BURST_P100",Schedule::Burst,true,100),("START_SLOW",Schedule::StartupSlow,false,90),("ALTERNATING",Schedule::Alternating,false,90)]{
                let mut c=case(label,Aud::Original,Payload::Original,schedule,paced,fps);c.floor_pct=pct;v.push(c);
            }
            v.push(case("BURST_FILL2048",Aud::Original,Payload::Minimum(2048),Schedule::Burst,false,fps));
            v.push(case("BURST_FILL2048_P90",Aud::Original,Payload::Minimum(2048),Schedule::Burst,true,fps));
        }
        v.push(case("BASE_REPEAT",Aud::Original,Payload::Original,Schedule::Nominal,false,fps));
    }
    if real{
        for (label,aud,payload,paced) in [("REC",Aud::Original,Payload::Original,false),("REC_P90",Aud::Original,Payload::Original,true),("REC_F512",Aud::Original,Payload::Minimum(512),false),("REC_F2048",Aud::Original,Payload::Minimum(2048),false),("REC_F8192",Aud::Original,Payload::Minimum(8192),false),("REC_AUD_F2048",Aud::Insert,Payload::Minimum(2048),false),("REC_F2048_P90",Aud::Original,Payload::Minimum(2048),true)]{v.push(case(label,aud,payload,Schedule::Recorded,paced,60));}
    }
    // Untimed full-frame checks for every tested bitstream transform on
    // the two primary inputs; reduced control set for the other fixtures.
    let mut q=case("BASE",Aud::Original,Payload::Original,Schedule::Nominal,false,30);q.quality=true;v.push(q);
    q=case("AUD",Aud::Insert,Payload::Original,Schedule::Nominal,false,30);q.quality=true;v.push(q);
    for &(label,aud,payload) in &VARIANTS{
        if primary||matches!(label,"F512"|"F2048"|"F8192"|"AUD_F2048"|"PREFIX4"){
            let mut c=case(label,aud,payload,Schedule::Nominal,false,30);c.quality=true;v.push(c);
        }
    }
    v
}
fn planned_gap(c:Case,i:usize,recorded:Option<&[u64]>)->u64{
    if i==0{return 0;}let p=if c.fps==60{16_667}else{33_333};
    match c.schedule{Schedule::Nominal=>p,Schedule::Burst=>if i%2==1{4_000}else{p*2-4_000},Schedule::Recorded=>recorded.expect("recorded case")[i],Schedule::StartupSlow=>if i<=8{p+5_000}else{p},Schedule::Alternating=>if i%2==1{p*3/4}else{p*5/4}}
}
fn floor(fps:u64,i:usize,pct:u64)->u64{
    let p=if fps==60{16_667}else{33_333};match i{0=>0,1=>p.max(20_000),2..=15=>p,_=>p*pct/100}
}
fn wait_until(deadline:Instant){if let Some(d)=deadline.checked_duration_since(Instant::now()){std::thread::sleep(d);}}
fn percentile(v:&mut [u64],q:usize)->u64{if v.is_empty(){return 0;}v.sort_unstable();v[((v.len()*q).div_ceil(100)).saturating_sub(1).min(v.len()-1)]}
fn hex_digest(d:&[u8])->String{ring::digest::digest(&ring::digest::SHA256,d).as_ref().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("")}
fn full_hash(target:VideoTextureTarget)->String{
    // Output is the same dedicated scratch buffer used by B403. Decoder call
    // completed synchronously; no renderer or concurrent writer touches it.
    let len=(target.pitch*544)as usize;
    let mut buf=vec![0u8;len];
    unsafe{std::ptr::copy_nonoverlapping(target.ptr as *const u8,buf.as_mut_ptr(),len);}
    hex_digest(&buf)
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Outcome{Valid,InitFailed,DecodeFailed,Aborted}
fn run_case(f:&Fixture<'_>,name:&str,c:Case,recorded:Option<(&[u64],&[u64])>,events:&mut sdl2::EventPump,report:&mut BufWriter<File>,target:VideoTextureTarget,phy:bool)->Result<Outcome>{
    writeln!(report,"CASE fixture={name} variant={} input={}x{} output=960x544 memory={} refs=1 fps={} schedule={} aud={} payload={} padding={} paced={} floor_pct={} quality_only={}",c.label,f.w,f.h,if phy{"PHYCONT_NC"}else{"CDRAM"},c.fps,c.schedule.label(),c.aud.label(),c.payload.label(),c.pad,c.paced,c.floor_pct,c.quality)?;report.flush()?;
    let config=DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:960,output_height:544};
    let start=Instant::now();
    let mut dec=match ModernDecoder::try_new(config,1,phy){Ok(d)=>d,Err(e)=>{writeln!(report,"INIT_FAILED {e:#}")?;report.flush()?;return Ok(Outcome::InitFailed);}};
    writeln!(report,"INIT_OK init_us={}",us(start.elapsed()))?;
    // Prepare all transformations before timing. Never edit slice/SPS/PPS bits.
    let prepared=f.aus.iter().enumerate().map(|(i,a)|prepare(a,c.aud,c.payload,i).map_err(anyhow::Error::msg)).collect::<Result<Vec<_>>>()?;
    let input_bytes=f.aus.iter().map(|a|a.len()).sum::<usize>();let es_bytes=prepared.iter().map(Vec::len).sum::<usize>();
    writeln!(report,"PAYLOAD original_bytes={input_bytes} submitted_bytes={es_bytes} extra_bytes={} changed_aus={}",es_bytes.saturating_sub(input_bytes),prepared.iter().zip(&f.aus).filter(|(a,b)|a.as_slice()!=**b).count())?;
    let mut pts=vec![0u64;f.aus.len()];
    let mut submits=vec![None;f.aus.len()];
    let mut arrivals=vec![None;f.aus.len()];
    let mut ages=Vec::new();let mut arrival_ages=Vec::new();let mut calls=Vec::new();let mut pic_calls=Vec::new();let mut gaps=Vec::new();
    let(mut outputs,mut matched,mut unmatched,mut empty,mut first,mut after_start_empty,mut lag_max,mut lag_last)=(0u64,0u64,0u64,0u64,0u64,0u64,0u64,0u64);
    let(mut duplicates,mut reversed,mut last_returned)=(0u64,0u64,0u64);
    let(mut small,mut small_empty)=(0u64,0u64);
    let mut rows=String::new();use std::fmt::Write as _;
    let mut prev=None;let mut arrival=Instant::now();let mut first_at=None;let mut last_at=None;let mut stamp=0u64;let mut failed=false;
    let mut returned_ids=std::collections::BTreeSet::new();
    for(i,source)in prepared.iter().enumerate(){
        if abort(events){report.write_all(rows.as_bytes())?;writeln!(report,"ABORTED")?;report.flush()?;return Ok(Outcome::Aborted);}
        let mut au=Vec::with_capacity(source.len()+c.pad);au.extend_from_slice(source);
        let planned=planned_gap(c,i,recorded.map(|v|v.0));
        if c.quality{arrival=Instant::now();}else{arrival+=Duration::from_micros(planned);wait_until(arrival);}
        if c.paced{if let Some(t)=prev{wait_until(t+Duration::from_micros(floor(c.fps,i,c.floor_pct)));}}
        let now=Instant::now();let gap=prev.map_or(0,|t:Instant|us(now.saturating_duration_since(t)));if i>0{gaps.push(gap);}prev=Some(now);first_at.get_or_insert(now);last_at=Some(now);
        stamp=if c.schedule==Schedule::Recorded{recorded.expect("recorded case").1[i]}else{stamp+90_000/c.fps};
        pts[i]=stamp;submits[i]=Some(now);arrivals[i]=Some(arrival);
        let original_bytes=f.aus[i].len();if original_bytes<100{small+=1;}
        let returned=dec.decode_with_padding(&mut au,target,stamp,c.pad);
        let done=Instant::now();let call=us(done.saturating_duration_since(now));calls.push(call);
        let kind=if super::lab_capture::has_idr(f.aus[i]){"IDR"}else{"P"};
        match returned{
            Ok(Some(id))=>{
                outputs+=1;pic_calls.push(call);if first==0{first=i as u64+1;}
                if !returned_ids.insert(id){duplicates+=1;}
                if last_returned>id{reversed+=1;}last_returned=id;
                let hash=if c.quality{full_hash(target)}else{format!("{:016x}",fingerprint(target,544))};
                if let Some((j,t))=pts[..=i].iter().position(|&v|v==id).and_then(|j|submits[j].take().map(|t|(j,t))){
                    let lag=(i-j)as u64;let age=us(done.saturating_duration_since(t));let arrival_age=us(done.saturating_duration_since(arrivals[j].expect("recorded arrival")));matched+=1;ages.push(age);arrival_ages.push(arrival_age);lag_max=lag_max.max(lag);lag_last=lag;
                    let _=writeln!(rows,"AU={} kind={kind} bytes={original_bytes} es_bytes={} pts={stamp} returned_pts={id} planned_gap_us={planned} gap_us={gap} call_us={call} output_au={} lag={lag} age_us={age} arrival_age_us={arrival_age} hash={hash}",i+1,source.len(),j+1);
                }else{unmatched+=1;let _=writeln!(rows,"AU={} kind={kind} bytes={original_bytes} gap_us={gap} call_us={call} unmatched_pts={id} hash={hash}",i+1);}
            }
            Ok(None)=>{empty+=1;if original_bytes<100{small_empty+=1;}if first!=0{after_start_empty+=1;}let _=writeln!(rows,"AU={} kind={kind} bytes={original_bytes} es_bytes={} planned_gap_us={planned} gap_us={gap} call_us={call} no_output",i+1,source.len());}
            Err(e)=>{let _=writeln!(rows,"AU={} DECODE_FAILED {e:#}",i+1);failed=true;break;}
        }
        if c.quality{std::thread::sleep(Duration::from_millis(34));}
    }
    drop(dec);report.write_all(rows.as_bytes())?;
    let elapsed=first_at.zip(last_at).map_or(0,|(a,b)|us(b.saturating_duration_since(a)));
    let submitted=calls.len() as u64;let total=calls.iter().sum::<u64>();let pic_total=pic_calls.iter().sum::<u64>();let age_total=ages.iter().sum::<u64>();let arrival_total=arrival_ages.iter().sum::<u64>();
    let call95=percentile(&mut calls,95);let age95=percentile(&mut ages,95);let arrival95=percentile(&mut arrival_ages,95);let gap95=percentile(&mut gaps,95);
    writeln!(report,"SUMMARY failed={failed} quality_only={} submitted={submitted} outputs={outputs} empty={empty} empty_after_first={after_start_empty} first_output_au={first} unreturned_count={} matched={matched} unmatched={unmatched} duplicate_pts={duplicates} reversed_pts={reversed} small_au={small} small_au_no_output={small_empty} elapsed_us={elapsed} feed_fps_x100={} gap_p95_us={gap95} call_avg_us={} call_p95_us={call95} picture_avg_us={} age_avg_us={} age_p95_us={age95} arrival_age_avg_us={} arrival_age_p95_us={arrival95} lag_last={lag_last} lag_max={lag_max}",c.quality,submitted.saturating_sub(outputs),submitted.saturating_sub(1)*100_000_000/elapsed.max(1),total/submitted.max(1),pic_total/outputs.max(1),age_total/matched.max(1),arrival_total/matched.max(1))?;
    report.flush()?;Ok(if !failed&&submitted==f.aus.len() as u64&&matched>0&&unmatched==0&&duplicates==0&&reversed==0{Outcome::Valid}else{Outcome::DecodeFailed})
}
pub(crate) fn run()->Result<()>{
    std::fs::create_dir_all(DIR)?;let _=std::fs::remove_file(PATH);let mut report=BufWriter::new(File::create(PATH)?);
    writeln!(report,"GreenVita AVCDEC Offline Lab / build 406 / decoder 35984d23ae6a30b723db4807041ebf48c09c7092 / 544p / exact PTS / CDRAM preferred, explicit PHYCONT fallback / no network")?;
    writeln!(report,"All timing cases use sparse fingerprints; separate QUALITY cases use full SHA256 and are excluded from latency rankings. NAL filler suffixes and prefix normalization only; no slice or SPS/PPS rewriting. Arrival age includes simulated pacing wait. No GPU handoff/audio/input.")?;
    let _clocks=crate::experimental::PerformanceMode::engage();
    #[cfg(target_os="vita")]{use vitasdk_sys::*;let c=unsafe{[scePowerGetArmClockFrequency(),scePowerGetBusClockFrequency(),scePowerGetGpuClockFrequency(),scePowerGetGpuXbarClockFrequency()]};writeln!(report,"CLOCKS arm={} bus={} gpu={} xbar={}",c[0],c[1],c[2],c[3])?;}
    // Match the successful B403 scratch size and reservation ordering.
    let scratch=CdramBlock::allocate("avc_lab_output",1280*720*2).context("B403-size CDRAM scratch allocation")?;
    writeln!(report,"MEMORY before_reserve {}",super::memory::free_memory_summary())?;
    super::memory::reserve_decoder_cdram();writeln!(report,"OUTPUT_SCRATCH CDRAM capacity={}",scratch.capacity())?;
    writeln!(report,"MEMORY after_reserve {}",super::memory::free_memory_summary())?;report.flush()?;
    let sdl=sdl2::init().map_err(anyhow::Error::msg)?;let video=sdl.video().map_err(anyhow::Error::msg)?;
    let window=video.window("GreenVita AVCDEC Lab B406",W,H).position_centered().build().context("lab window")?;
    let mut canvas=window.into_canvas().accelerated().build().map_err(anyhow::Error::msg)?;let mut events=sdl.event_pump().map_err(anyhow::Error::msg)?;
    let ctx=egui::Context::default();let mut painter=SdlEguiPainter::default();
    screen(&mut canvas,&ctx,&mut painter,"MEMORY PREFLIGHT","Checking decoder allocation before running tests",0.)?;
    writeln!(report,"MEMORY renderer_ready {}",super::memory::free_memory_summary())?;
    let cfg=DecoderConfig{decode_width:1280,decode_height:720,output_width:960,output_height:544};
    // One successful preflight determines the memory type for the entire run.
    // Never mix different memory types in latency rankings.
    let phy=match ModernDecoder::try_new(cfg,1,false){
        Ok(d)=>{drop(d);writeln!(report,"PREFLIGHT_OK memory=CDRAM")?;false},
        Err(e)=>{
            writeln!(report,"PREFLIGHT_CDRAM_FAILED {e:#}")?;
            super::memory::release_reserved_decoder_cdram();
            match ModernDecoder::try_new(cfg,1,true){
                Ok(d)=>{drop(d);writeln!(report,"PREFLIGHT_OK memory=PHYCONT_NC fallback=true")?;true},
                Err(e)=>{writeln!(report,"PREFLIGHT_FATAL {e:#}")?;report.flush()?;
                    screen(&mut canvas,&ctx,&mut painter,"MEMORY ERROR","Neither decoder allocation succeeded. Report saved.",0.)?;
                    while !abort(&mut events){std::thread::sleep(Duration::from_millis(100));}return Ok(());}
            }
        }
    };
    writeln!(report,"MEMORY after_preflight {}",super::memory::free_memory_summary())?;
    writeln!(report,"RUN_MEMORY {}",if phy{"PHYCONT_NC"}else{"CDRAM"})?;report.flush()?;
    let captured=super::lab_capture::load();
    let capture=match &captured{Ok(data)=>match super::lab_capture::parse(data){Ok(c)=>{writeln!(report,"LOCAL_CAPTURE validated bytes={} aus={} sha256={}",data.len(),c.fixture.aus.len(),hex_digest(data))?;Some(c)},Err(e)=>{writeln!(report,"LOCAL_CAPTURE skipped: {e:#}")?;None}},Err(e)=>{writeln!(report,"LOCAL_CAPTURE unavailable: {e:#}")?;None}};
    let mut fixtures=Vec::new();
    // Real capture first, so a partial report remains useful.
    if let Some(c)=&capture{fixtures.push(("xbox-local",Fixture{w:c.fixture.w,h:c.fixture.h,aus:c.fixture.aus.clone()},Some((c.gaps.as_slice(),c.pts.as_slice()))));}
    for(name,data)in FIXTURES{fixtures.push((name,parse(data).map_err(anyhow::Error::msg)?,None));writeln!(report,"FIXTURE {name} sha256={}",hex_digest(data))?;}
    let count:usize=fixtures.iter().map(|(name,_,r)|cases(name,r.is_some()).len()).sum();
    writeln!(report,"CASES_PLANNED {count}")?;report.flush()?;let(mut n,mut valid,mut init_failed,mut decode_failed)=(0usize,0usize,0usize,0usize);
    for(name,f,recorded)in fixtures{
        for c in cases(name,recorded.is_some()){
            let target=VideoTextureTarget{ptr:scratch.ptr as usize,pitch:960*2,capacity:scratch.capacity()};unsafe{std::ptr::write_bytes(scratch.ptr,0,(960*544*2)as usize);}
            n+=1;screen(&mut canvas,&ctx,&mut painter,&format!("Test {n} / {count}"),&format!("{name} | {} | {} FPS | {}{}",c.label,c.fps,if phy{"PHYCONT"}else{"CDRAM"},if c.quality{" | HASH"}else{""}),(n-1)as f32/count as f32)?;
            match run_case(&f,name,c,recorded,&mut events,&mut report,target,phy)?{
                Outcome::Valid=>valid+=1,
                Outcome::InitFailed=>{init_failed+=1;
                    // Stop rather than produce another misleading complete report.
                    writeln!(report,"STOPPED reason=allocation_failed attempted={n} planned={count} valid={valid} init_failed={init_failed} decode_failed={decode_failed}")?;report.flush()?;
                    screen(&mut canvas,&ctx,&mut painter,"ALLOCATION FAILED","Partial report saved. No further cases attempted.",n as f32/count as f32)?;
                    while !abort(&mut events){std::thread::sleep(Duration::from_millis(100));}return Ok(());}
                Outcome::DecodeFailed=>decode_failed+=1,
                Outcome::Aborted=>{writeln!(report,"STOPPED reason=user_abort attempted={n} valid={valid} init_failed={init_failed} decode_failed={decode_failed}")?;report.flush()?;return Ok(());}
            }
        }
    }
    super::memory::release_reserved_decoder_cdram();
    writeln!(report,"COMPLETE cases={n} valid={valid} init_failed={init_failed} decode_failed={decode_failed} memory={}",if phy{"PHYCONT_NC"}else{"CDRAM"})?;report.flush()?;
    screen(&mut canvas,&ctx,&mut painter,if valid==count{"TESTS COMPLETE"}else{"TESTS FINISHED WITH FAILURES"},&format!("{valid}/{count} valid. Report saved. PS button to exit."),1.)?;
    while !abort(&mut events){std::thread::sleep(Duration::from_millis(100));}Ok(())
}
