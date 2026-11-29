//! Standalone, offline AVCDEC experiment. No streaming, renderer texture handoff or account access.
use super::{DecoderConfig,VideoTextureTarget,lab_modern::ModernDecoder,memory::CdramBlock,lab_fixture::{Fixture,parse}};
use anyhow::{Result,Context};
use std::{fs::File,io::{BufWriter,Write},time::{Duration,Instant}};
use sdl2::{event::Event,pixels::Color};
use crate::shell::egui_painter::SdlEguiPainter;
const DIR:&str="ux0:data/green-vita-avc-lab";
const PATH:&str="ux0:data/green-vita-avc-lab/avcdec-lab-report-b407.txt";
const W:u32=960;const H:u32=544;
const FIXTURES:[(&str,&[u8]);4]=[("single",include_bytes!("../../../lab-fixtures/single.aupack")),("multi",include_bytes!("../../../lab-fixtures/multi.aupack")),("small",include_bytes!("../../../lab-fixtures/small.aupack")),("small_weighted_off",include_bytes!("../../../lab-fixtures/small_weighted_off.aupack"))];
use super::lab_transform::{Aud,Payload,prepare};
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
            ui.label(egui::RichText::new("ux0:data/green-vita-avc-lab/avcdec-lab-report-b407.txt").size(18.));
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


use super::lab407_plan::{Flow,Pace,Stamp,Adaptive,min_gap,stamps,aligned_offset};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Buffer{Fresh,Reuse,Aligned(usize),Live}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Load{None,Render,Cpu,Both}
#[derive(Clone,Copy)]
struct Case{label:&'static str,flow:Flow,fps:u64,pace:Pace,payload:Payload,aud:Aud,buffer:Buffer,slots:usize,stamp:Stamp,reset:bool,quality:bool,load:Load}
fn base(label:&'static str,flow:Flow,fps:u64)->Case{Case{label,flow,fps,pace:Pace::None,payload:Payload::Minimum(2048),aud:Aud::Insert,buffer:Buffer::Reuse,slots:1,stamp:Stamp::Cadence,reset:false,quality:false,load:Load::None}}
fn cases(name:&str,real:bool)->Vec<Case>{
    let mut v=Vec::new();let primary=real||name=="small";
    for fps in [60,30]{
        v.push(base("B406_REFERENCE",Flow::Nominal,fps));
        v.push(Case{label:"ORIGINAL_CONTROL",aud:Aud::Original,payload:Payload::Original,..base("",Flow::Nominal,fps)});
        v.push(Case{label:"FRESH_BUFFER",buffer:Buffer::Fresh,..base("",Flow::Nominal,fps)});
        v.push(Case{label:"LIVE_PREP",buffer:Buffer::Live,..base("",Flow::Nominal,fps)});
        for (label,payload) in [("AUD_F1024",Payload::Minimum(1024)),("AUD_F4096",Payload::Minimum(4096)),("AUD_SPLIT2048",Payload::SplitMinimum(2048)),("AUD_START16",Payload::StartupMinimum(2048)),("AUD_PREFIX2048",Payload::PrefixMinimum(2048)),("AUD_ADAPTIVE",Payload::Adaptive)]{
            if primary||matches!(label,"AUD_PREFIX2048"|"AUD_ADAPTIVE"){v.push(Case{payload,..base(label,Flow::Nominal,fps)});}
        }
        for (label,slots) in [("SLOTS2",2),("SLOTS3",3)]{v.push(Case{slots,..base(label,Flow::Nominal,fps)});}
        if primary{
            for (label,align) in [("ALIGN64",64),("ALIGN256",256),("ALIGN4096",4096)]{v.push(Case{buffer:Buffer::Aligned(align),..base(label,Flow::Nominal,fps)});}
            for (label,stamp) in [("FIXED60_PTS",Stamp::Fixed60),("FIXED30_PTS",Stamp::Fixed30),("PTS_WRAP",Stamp::Offset)]{v.push(Case{stamp,..base(label,Flow::Nominal,fps)});}
            for (label,pace) in [("BURST",Pace::None),("P70",Pace::Floor(70)),("P80",Pace::Floor(80)),("P90",Pace::Floor(90)),("P100",Pace::Floor(100)),("QUEUE_PACE",Pace::QueueAware)]{v.push(Case{pace,..base(label,Flow::Burst,fps)});}
        }
        v.push(base("REFERENCE_REPEAT",Flow::Nominal,fps));
    }
    for (label,flow) in [("DOWN",Flow::Down),("UP",Flow::Up),("DOWN_MID_GOP",Flow::DownMid),("UP_MID_GOP",Flow::UpMid),("ROUND_TRIP",Flow::Round)]{
        v.push(base(label,flow,60));
        if primary{
            v.push(Case{label:"TRANSITION_ADAPTIVE",pace:Pace::Adaptive,..base(label,flow,60)});
            v.push(Case{label:"TRANSITION_QUEUE",pace:Pace::QueueAware,..base(label,flow,60)});
            v.push(Case{label:"TRANSITION_SLOTS3",slots:3,..base(label,flow,60)});
        }
    }
    for flow in [Flow::Down,Flow::Up]{v.push(Case{label:"RESET_AT_CLEAN_IDR",reset:true,..base("",flow,60)});}
    if primary{
        for flow in [Flow::DownBurst,Flow::UpBurst]{
            for (label,pace) in [("TRANSITION_BURST",Pace::None),("TRANSITION_BURST_ADAPTIVE",Pace::Adaptive),("TRANSITION_BURST_QUEUE",Pace::QueueAware)]{v.push(Case{pace,..base(label,flow,60)});}
        }
        for fps in [60,30]{
            for (label,load) in [("RENDER_LOAD",Load::Render),("PCM_CPU_LOAD",Load::Cpu),("COMBINED_LOAD",Load::Both)]{v.push(Case{load,..base(label,Flow::Nominal,fps)});}
        }
    }
    if real{
        for (label,pace) in [("REC_REFERENCE",Pace::None),("REC_P90",Pace::Floor(90)),("REC_QUEUE",Pace::QueueAware)]{v.push(Case{pace,..base(label,Flow::Recorded,60)});}
        v.push(Case{slots:3,..base("REC_SLOTS3",Flow::Recorded,60)});
        v.push(base("LONG_60",Flow::Long,60));v.push(base("LONG_30",Flow::Long,30));
    }
    // Full SHA256 passes with deliberately slow feeding; don't rank their timing.
    // Retain source-index and repeat number for exact pixel comparisons.
    for (label,aud,payload) in [("Q_ORIGINAL",Aud::Original,Payload::Original),("Q_REFERENCE",Aud::Insert,Payload::Minimum(2048)),("Q_F1024",Aud::Insert,Payload::Minimum(1024)),("Q_F4096",Aud::Insert,Payload::Minimum(4096)),("Q_SPLIT",Aud::Insert,Payload::SplitMinimum(2048)),("Q_START16",Aud::Insert,Payload::StartupMinimum(2048)),("Q_PREFIX",Aud::Insert,Payload::PrefixMinimum(2048)),("Q_ADAPTIVE",Aud::Insert,Payload::Adaptive)]{
        if primary||matches!(label,"Q_ORIGINAL"|"Q_REFERENCE"|"Q_PREFIX"|"Q_ADAPTIVE"){v.push(Case{aud,payload,quality:true,..base(label,Flow::Nominal,30)});}
    }
    for (label,slots,buffer) in [("Q_SLOTS2",2,Buffer::Reuse),("Q_SLOTS3",3,Buffer::Reuse),("Q_ALIGN4096",1,Buffer::Aligned(4096)),("Q_LIVE_PREP",1,Buffer::Live)]{
        if primary||slots==3{v.push(Case{slots,buffer,quality:true,..base(label,Flow::Nominal,30)});}
    }
    v
}
fn wait_until(deadline:Instant){if let Some(d)=deadline.checked_duration_since(Instant::now()){std::thread::sleep(d);}}
fn percentile(v:&mut [u64],q:usize)->u64{if v.is_empty(){return 0;}v.sort_unstable();v[((v.len()*q).div_ceil(100)).saturating_sub(1).min(v.len()-1)]}
fn avg(v:&[u64])->u64{v.iter().sum::<u64>()/v.len().max(1) as u64}
fn hex_digest(d:&[u8])->String{ring::digest::digest(&ring::digest::SHA256,d).as_ref().iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("")}
fn full_hash(target:VideoTextureTarget)->String{
    let len=(target.pitch*544)as usize;let mut buf=vec![0u8;len];
    unsafe{std::ptr::copy_nonoverlapping(target.ptr as *const u8,buf.as_mut_ptr(),len);}
    hex_digest(&buf)
}
#[derive(Default)]struct Phase{
    calls:Vec<u64>,ages:Vec<u64>,arrival_ages:Vec<u64>,lags:Vec<u64>,gaps:Vec<u64>,prep:Vec<u64>,waits:Vec<u64>,render:Vec<u64>,
    first:Option<Instant>,last:Option<Instant>,outputs:u64,empty:u64,reset_dropped:u64,
}
fn phase_line(report:&mut BufWriter<File>,i:usize,p:&mut Phase)->Result<()>{
    let n=p.calls.len();let elapsed=p.first.zip(p.last).map_or(0,|(a,b)|us(b.saturating_duration_since(a)));
    writeln!(report,"PHASE phase={i} calls={n} outputs={} empty={} reset_dropped={} feed_fps_x100={} call_avg_us={} call_p95_us={} prep_avg_us={} prep_p95_us={} pace_avg_us={} render_avg_us={} gap_p95_us={} matched={} age_avg_us={} age_p95_us={} arrival_age_avg_us={} arrival_age_p95_us={} lag_x100={} lag_max={} lag_last={}",p.outputs,p.empty,p.reset_dropped,(n.saturating_sub(1)as u64)*100_000_000/elapsed.max(1),avg(&p.calls),percentile(&mut p.calls,95),avg(&p.prep),percentile(&mut p.prep,95),avg(&p.waits),avg(&p.render),percentile(&mut p.gaps,95),p.ages.len(),avg(&p.ages),percentile(&mut p.ages,95),avg(&p.arrival_ages),percentile(&mut p.arrival_ages,95),avg(&p.lags.iter().map(|v|v*100).collect::<Vec<_>>()),p.lags.iter().max().copied().unwrap_or(0),p.lags.last().copied().unwrap_or(0))?;
    Ok(())
}
struct CpuLoad{stop:std::sync::Arc<std::sync::atomic::AtomicBool>,thread:Option<std::thread::JoinHandle<u64>>}
impl CpuLoad{
    fn start()->Result<Self>{
        use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
        let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();
        let thread=std::thread::Builder::new().name("lab-pcm-load".into()).spawn(move||{
            #[cfg(target_os="vita")]unsafe{let _=vitasdk_sys::sceKernelChangeThreadCpuAffinityMask(vitasdk_sys::sceKernelGetThreadId(),vitasdk_sys::SCE_KERNEL_CPU_MASK_USER_2 as i32);}
            let mut pcm=[0i16;2048];let mut n=0u64;
            while !flag.load(Ordering::Relaxed){
                for k in 0..32{for (i,x) in pcm.iter_mut().enumerate(){*x=x.wrapping_add((i as i16).wrapping_mul(k));}std::hint::black_box(&pcm);}
                n+=1;std::thread::sleep(Duration::from_millis(10));
            }n
        })?;Ok(Self{stop,thread:Some(thread)})
    }
    fn finish(&mut self)->u64{self.stop.store(true,std::sync::atomic::Ordering::Relaxed);self.thread.take().and_then(|t|t.join().ok()).unwrap_or(0)}
}
impl Drop for CpuLoad{fn drop(&mut self){let _=self.finish();}}
fn render_load(canvas:&mut Canvas)->Result<()>{
    // Synchronous SDL/GXM work, NOT the streaming app's concurrent renderer.
    canvas.set_draw_color(Color::RGB(12,20,25));canvas.clear();
    for i in 0..32{canvas.set_draw_color(Color::RGB(20+i*3,60+i*2,90));canvas.fill_rect(sdl2::rect::Rect::new((i as i32%8)*120,(i as i32/8)*136,120,136)).map_err(anyhow::Error::msg)?;}
    canvas.present();Ok(())
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Outcome{Valid,InitFailed,DecodeFailed,Aborted}
fn clean_idr(au:&[u8])->bool{
    let mut mask=0u32;let mut from=0;
    while let Some((_,n))=super::lab_capture::start_code(au,from){if let Some(h)=au.get(n){mask|=1u32<<(h&31);}from=n;}
    let need=(1<<5)|(1<<7)|(1<<8);mask&need==need
}
fn run_case(f:&Fixture<'_>,name:&str,c:Case,recorded:Option<(&[u64],&[u64])>,events:&mut sdl2::EventPump,report:&mut BufWriter<File>,targets:&[VideoTextureTarget;3],phy:bool,canvas:&mut Canvas)->Result<Outcome>{
    let count=c.flow.frames();
    writeln!(report,"CASE fixture={name} variant={} flow={:?} fps={} pace={:?} payload={} aud={} buffer={:?} slots={} stamp={:?} reset={} quality_only={} load={:?} frames={count} memory={}",c.label,c.flow,c.fps,c.pace,c.payload.label(),c.aud.label(),c.buffer,c.slots,c.stamp,c.reset,c.quality,c.load,if phy{"PHYCONT_NC"}else{"CDRAM"})?;report.flush()?;
    let cfg=DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:960,output_height:544};
    let start=Instant::now();
    let mut dec=match ModernDecoder::try_new(cfg,1,phy){Ok(d)=>d,Err(e)=>{writeln!(report,"INIT_FAILED {e:#}")?;report.flush()?;return Ok(Outcome::InitFailed);}};
    writeln!(report,"INIT_OK init_us={}",us(start.elapsed()))?;
    let prepared=f.aus.iter().enumerate().map(|(i,a)|prepare(a,c.aud,c.payload,i).map_err(anyhow::Error::msg)).collect::<Result<Vec<_>>>()?;
    let max=prepared.iter().map(Vec::len).max().unwrap_or(0);
    let mut reuse=Vec::with_capacity(max+64+4096);
    let mut pts=std::collections::BTreeMap::<u64,(usize,Instant,Instant)>::new();
    let mut seen=std::collections::BTreeSet::<u64>::new();let mut last_id=0;
    let mut phases:Vec<Phase>=(0..6).map(|_|Phase::default()).collect();
    let mut prev:Option<Instant>=None;let mut arrival=Instant::now();let mut stamp=if c.stamp==Stamp::Offset{u32::MAX as u64-6000}else{0};
    let mut adapt=Adaptive::default();let mut since_reset=0usize;
    let mut failed=false;let(mut submitted,mut outputs,mut empty,mut unmatched,mut duplicates,mut reversed,mut reset_dropped,mut multi_calls,mut extra_bytes)=(0usize,0usize,0usize,0usize,0usize,0usize,0usize,0usize,0usize);
    let mut cpu=if matches!(c.load,Load::Cpu|Load::Both){Some(CpuLoad::start()?)}else{None};
    let mut rows=String::new();use std::fmt::Write as _;
    for i in 0..count{
        if abort(events){report.write_all(rows.as_bytes())?;writeln!(report,"ABORTED")?;report.flush()?;return Ok(Outcome::Aborted);}
        let j=i%f.aus.len();let phase=c.flow.phase(i);let fps=c.flow.fps(i,c.fps);
        let planned=c.flow.gap(i,c.fps,recorded.map(|r|r.0));
        if c.quality{arrival=Instant::now();}else{arrival+=Duration::from_micros(planned);wait_until(arrival);}
        let mut reset_us=0;
        if c.reset&&i==120{
            if !clean_idr(f.aus[j]){writeln!(report,"RESET_SKIPPED no clean IDR")?;failed=true;break;}
            let t=Instant::now();drop(dec);
            let discarded=pts.len();reset_dropped+=discarded;phases[phase].reset_dropped+=discarded as u64;pts.clear();
            dec=match ModernDecoder::try_new(cfg,1,phy){Ok(d)=>d,Err(e)=>{writeln!(report,"REINIT_FAILED {e:#}")?;report.write_all(rows.as_bytes())?;report.flush()?;return Ok(Outcome::InitFailed);}};
            reset_us=us(t.elapsed());since_reset=0;prev=None;
            writeln!(report,"RESET au={} dropped_pending={discarded} reset_us={reset_us}",i+1)?;
        }
        let pace_fps=adapt.observe(fps);
        let before_wait=Instant::now();
        let behind=us(before_wait.saturating_duration_since(arrival));
        let pf=if c.pace==Pace::Adaptive{pace_fps}else{fps};
        if let Some(t)=prev{wait_until(t+Duration::from_micros(min_gap(c.pace,pf,since_reset,behind)));}
        let wait=us(before_wait.elapsed());
        let prep_start=Instant::now();
        let mut fresh=Vec::new();
        let live;
        let source=if c.buffer==Buffer::Live{
            live=prepare(f.aus[j],c.aud,c.payload,j).map_err(anyhow::Error::msg)?;
            &live
        }else{&prepared[j]};
        let buf=if c.buffer==Buffer::Fresh{&mut fresh}else{&mut reuse};
        let alignment=match c.buffer{Buffer::Aligned(n)=>n,_=>1};
        buf.clear();buf.try_reserve(source.len()+64+alignment).map_err(|_|anyhow::anyhow!("lab ES allocation"))?;
        let offset=aligned_offset(buf.as_ptr() as usize,alignment);
        buf.resize(offset+source.len()+64,0);buf[offset..offset+source.len()].copy_from_slice(source);
        let prep_us=us(prep_start.elapsed());extra_bytes+=source.len().saturating_sub(f.aus[j].len());
        let now=Instant::now();let gap=prev.map_or(0,|t|us(now.saturating_duration_since(t)));prev=Some(now);since_reset+=1;
        let (id,dts)=if c.flow==Flow::Recorded{let x=recorded.expect("recorded").1[i];(x,x)}else{stamps(stamp,fps,c.stamp)};stamp=id;
        pts.insert(id,(i,now,arrival));
        let returned=dec.decode_input(&mut buf[offset..],source.len() as u32,id,dts,&targets[..c.slots]);
        let done=Instant::now();let call=us(done.saturating_duration_since(now));submitted+=1;
        let p=&mut phases[phase];p.first.get_or_insert(now);p.last=Some(now);p.calls.push(call);p.prep.push(prep_us);p.waits.push(wait);if gap>0{p.gaps.push(gap);}
        match returned{
            Ok(r)=>{
                let n=r.iter().flatten().count();if n>1{multi_calls+=1;}
                if n==0{empty+=1;p.empty+=1;}
                let _=writeln!(rows,"AU={} source_au={} repeat={} phase={phase} fps={fps} planned_gap_us={planned} gap_us={gap} pace_wait_us={wait} prep_us={prep_us} reset_us={reset_us} pts={id} bytes={} es_bytes={} input_mod64={} input_mod4096={} call_us={call} outputs={n}",i+1,j+1,i/f.aus.len(),f.aus[j].len(),source.len(),(buf.as_ptr() as usize+offset)%64,(buf.as_ptr() as usize+offset)%4096);
                for (rid,slot) in r.into_iter().flatten(){
                    outputs+=1;p.outputs+=1;if !seen.insert(rid){duplicates+=1;}if last_id>rid{reversed+=1;}last_id=rid;
                    let hash=if c.quality{full_hash(targets[slot])}else{format!("{:016x}",fingerprint(targets[slot],544))};
                    if let Some((k,t,a))=pts.remove(&rid){
                        let lag=(i-k) as u64;let age=us(done.saturating_duration_since(t));let aa=us(done.saturating_duration_since(a));
                        p.lags.push(lag);p.ages.push(age);p.arrival_ages.push(aa);
                        let _=writeln!(rows,"PIC returned_pts={rid} output_au={} source_au={} repeat={} output_source_phase={} call_phase={phase} slot={slot} lag={lag} age_us={age} arrival_age_us={aa} hash={hash}",k+1,k%f.aus.len()+1,k/f.aus.len(),c.flow.phase(k));
                    }else{unmatched+=1;let _=writeln!(rows,"PIC unmatched_pts={rid} slot={slot} hash={hash}");}
                }
            }
            Err(e)=>{let _=writeln!(rows,"AU={} DECODE_FAILED {e:#}",i+1);failed=true;break;}
        }
        if matches!(c.load,Load::Render|Load::Both){let t=Instant::now();render_load(canvas)?;p.render.push(us(t.elapsed()));}
        if c.quality{std::thread::sleep(Duration::from_millis(34));}
        if i%120==119{report.write_all(rows.as_bytes())?;rows.clear();report.flush()?;}
    }
    drop(dec);let cpu_batches=cpu.as_mut().map_or(0,|c|c.finish());report.write_all(rows.as_bytes())?;
    let matched:usize=phases.iter().map(|p|p.ages.len()).sum();
    for (i,p) in phases.iter_mut().enumerate(){if !p.calls.is_empty(){phase_line(report,i,p)?;}}
    writeln!(report,"SUMMARY failed={failed} quality_only={} submitted={submitted} outputs={outputs} empty={empty} matched={matched} unmatched={unmatched} duplicate_pts={duplicates} reversed_pts={reversed} pending_end={} reset_dropped={reset_dropped} multi_output_calls={multi_calls} extra_bytes={extra_bytes} pcm_cpu_batches={cpu_batches}",c.quality,pts.len())?;
    report.flush()?;
    Ok(if !failed&&submitted==count&&matched>0&&unmatched==0&&duplicates==0&&reversed==0&&matched+pts.len()+reset_dropped==submitted{Outcome::Valid}else{Outcome::DecodeFailed})
}
pub(crate) fn run()->Result<()>{
    std::fs::create_dir_all(DIR)?;let _=std::fs::remove_file(PATH);let mut report=BufWriter::new(File::create(PATH)?);
    writeln!(report,"GreenVita AVCDEC Offline Lab / build 407 / decoder 35984d23ae6a30b723db4807041ebf48c09c7092 / 544p / exact PTS / CDRAM preferred, explicit PHYCONT fallback / no network")?;
    writeln!(report,"All timing cases use sparse fingerprints; separate QUALITY cases use full SHA256 and are excluded from latency rankings. No slice/SPS/PPS rewriting; arrival age includes preparation, reset and pacing. Phase stats are grouped by return-call phase; source phase also logged. CPU PCM and synchronous GXM loads are simulations, not live audio/render handoff. No network or account.")?;
    let _clocks=crate::experimental::PerformanceMode::engage();
    #[cfg(target_os="vita")]{use vitasdk_sys::*;let c=unsafe{[scePowerGetArmClockFrequency(),scePowerGetBusClockFrequency(),scePowerGetGpuClockFrequency(),scePowerGetGpuXbarClockFrequency()]};writeln!(report,"CLOCKS arm={} bus={} gpu={} xbar={}",c[0],c[1],c[2],c[3])?;}
    // Independent non-overlapping output slots, allocated before SDL; reserve ordering from B405.
    let scratch=CdramBlock::allocate("avc_lab_output",3*1024*1024).context("three independent 1 MiB CDRAM scratch slots")?;
    let targets:[VideoTextureTarget;3]=std::array::from_fn(|i|VideoTextureTarget{ptr:scratch.ptr as usize+i*1024*1024,pitch:960*2,capacity:1024*1024});
    writeln!(report,"MEMORY before_reserve {}",super::memory::free_memory_summary())?;
    super::memory::reserve_decoder_cdram();writeln!(report,"OUTPUT_SCRATCH CDRAM capacity={}",scratch.capacity())?;
    writeln!(report,"MEMORY after_reserve {}",super::memory::free_memory_summary())?;report.flush()?;
    let sdl=sdl2::init().map_err(anyhow::Error::msg)?;let video=sdl.video().map_err(anyhow::Error::msg)?;
    let window=video.window("GreenVita AVCDEC Lab B407",W,H).position_centered().build().context("lab window")?;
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
            unsafe{std::ptr::write_bytes(scratch.ptr,0,3*1024*1024);}
            n+=1;screen(&mut canvas,&ctx,&mut painter,&format!("Test {n} / {count}"),&format!("{name} | {} | {:?} | {}{}",c.label,c.flow,if phy{"PHYCONT"}else{"CDRAM"},if c.quality{" | HASH"}else{""}),(n-1)as f32/count as f32)?;
            match run_case(&f,name,c,recorded,&mut events,&mut report,&targets,phy,&mut canvas)?{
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
