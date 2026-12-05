//! B424: offline production-decoder replay, separate from live GreenVita.
mod fixture;
use anyhow::{Result,Context,bail};
use sdl2::{event::Event,controller::Button,pixels::{Color,PixelFormatEnum},render::{Canvas,Texture},video::Window};
use std::{fs::{File,OpenOptions},io::{BufWriter,Write},sync::{Arc,atomic::Ordering::Relaxed},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
use crate::{settings::VideoQuality as Q,streaming::video::{DecoderConfig,DirectVideoOutput,VideoDecodeWorker,VideoTextureTarget},shell::egui_painter::SdlEguiPainter};
const W:u32=960;const H:u32=544;const DIR:&str="ux0:data/green-vita-deep-lab";
type Report=BufWriter<File>;
fn flush(r:&mut Report)->Result<()>{r.flush()?;r.get_ref().sync_all()?;Ok(())}
fn us(d:Duration)->u64{d.as_micros() as u64}
fn abort(e:&mut sdl2::EventPump)->bool{e.poll_iter().any(|v|matches!(v,Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::ControllerButtonDown{button:Button::B,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Escape),..}))}
fn screen(c:&mut Canvas<Window>,title:&str,detail:&str)->Result<()>{
 let ctx=egui::Context::default();let mut p=SdlEguiPainter::default();
 let out=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(960.,544.))),..Default::default()},|ctx|{
  egui::CentralPanel::default().show(ctx,|ui|{ui.add_space(35.);ui.heading(egui::RichText::new("GREENVITA / AVCDEC DEEP LAB B424").size(30.));ui.add_space(30.);ui.label(egui::RichText::new(title).size(28.));ui.add_space(22.);ui.label(egui::RichText::new(detail).size(20.));ui.add_space(22.);ui.label("Offline / no login / Circle: stop / logs saved progressively");ui.label(DIR);});
 });
 let prim=ctx.tessellate(out.shapes,out.pixels_per_point);c.set_draw_color(Color::RGB(10,18,23));c.clear();p.prepare(c,[W,H],out.pixels_per_point,&prim,&out.textures_delta)?;p.draw_prepared(c,&out.textures_delta)?;c.present();Ok(())
}
#[derive(Clone,Copy,Debug)]struct Profile{name:&'static str,mode:u64,fast:u64,slow:u64,quality:Q}
const fn p(name:&'static str,mode:u64,fast:u64,slow:u64)->Profile{Profile{name,mode,fast,slow,quality:Q::LowLatency}}
const BASE:Profile=p("baseline",0,2000,0);
const RECOVERY:Profile=p("backlog_recovery",4,2000,0);
const QUICK:[Profile;7]=[BASE,p("no_pull_control",1,0,0),p("depth2_phase_a",2,4000,12000),p("depth2_phase_b",2,7000,16000),p("depth1_phase_a",3,4000,12000),p("depth1_phase_b",3,7000,16000),p("baseline_repeat",0,2000,0)];
struct Hud{ctx:egui::Context,painter:SdlEguiPainter}
impl Hud{
 fn new()->Self{Self{ctx:egui::Context::default(),painter:SdlEguiPainter::default()}}
 fn update(&mut self,c:&mut Canvas<Window>,line:&str,detail:&str,fraction:f32)->Result<()>{
  let out=self.ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(960.,544.))),..Default::default()},|ctx|{
   egui::TopBottomPanel::top("deep_progress").show(ctx,|ui|{
    ui.label(egui::RichText::new(line).size(18.));ui.label(egui::RichText::new(detail).size(15.));ui.add(egui::ProgressBar::new(fraction.clamp(0.,1.)).desired_width(930.).show_percentage());
   });
  });let prim=self.ctx.tessellate(out.shapes,out.pixels_per_point);
  self.painter.prepare(c,[W,H],out.pixels_per_point,&prim,&out.textures_delta)?;
  Ok(())
 }
 fn draw(&mut self,c:&mut Canvas<Window>)->Result<()>{self.painter.draw_prepared(c,&egui::TexturesDelta::default())}
}
// Fixed 250us histogram, 2s overflow bucket; no allocations per frame.
struct Hist{bins:Vec<u64>,n:u64,sum:u64,min:u64,max:u64}
impl Hist{fn new()->Self{Self{bins:vec![0;8001],n:0,sum:0,min:u64::MAX,max:0}}fn add(&mut self,x:u64){self.bins[(x/250).min(8000)as usize]+=1;self.n+=1;self.sum=self.sum.saturating_add(x);self.min=self.min.min(x);self.max=self.max.max(x);}fn mean(&self)->u64{self.sum/self.n.max(1)}fn pct(&self,p:u64)->u64{if self.n==0{return 0;}let rank=(self.n*p).div_ceil(100);let mut s=0;for(i,n)in self.bins.iter().enumerate(){s+=n;if s>=rank{return if i==8000{self.max}else{((i+1)as u64*250-1).min(self.max)};}}self.max}fn write(&self,r:&mut Report,name:&str)->Result<()>{writeln!(r,"DIST {name} n={} min_us={} mean_us={} p50_us={} p95_us={} p99_us={} max_us={}",self.n,if self.n==0{0}else{self.min},self.mean(),self.pct(50),self.pct(95),self.pct(99),self.max)?;Ok(())}}
struct Resources{output:Arc<DirectVideoOutput>,worker:Option<VideoDecodeWorker>,textures:Vec<Texture>}
impl Drop for Resources{fn drop(&mut self){self.output.clear_targets();drop(self.worker.take());for t in self.textures.drain(..){unsafe{t.destroy();}}}}
fn allocate(c:&mut Canvas<Window>,quality:Q)->Result<Resources>{
 let mut res=Resources{output:Arc::new(DirectVideoOutput::new(W,H)),worker:None,textures:Vec::new()};
 let format=match quality{Q::Stable=>PixelFormatEnum::BGR565,Q::LowLatency=>PixelFormatEnum::NV12,Q::HighFidelity=>PixelFormatEnum::ABGR8888};
 if !c.info().texture_formats.contains(&format){bail!("format unavailable {format:?}");}
 if quality==Q::LowLatency{unsafe{sdl2::sys::SDL_SetYUVConversionMode(sdl2::sys::SDL_YUV_CONVERSION_MODE::SDL_YUV_CONVERSION_BT709);}}
 let mut targets=Vec::new();
 for _ in 0..3{
   let t=c.create_texture_streaming(format,W,H).map_err(anyhow::Error::msg)?;
   res.textures.push(t);let t=res.textures.last_mut().unwrap();
   if t.query().format!=format{bail!("format substituted");}
   if quality==Q::LowLatency{let luma=(W*H)as usize;let mut data=vec![128u8;luma*3/2];data[..luma].fill(16);t.update(None,&data,W as usize).map_err(anyhow::Error::msg)?;}
   let target=t.with_lock(None,|pixels,pitch|{let pitch=u32::try_from(pitch).ok()?;let capacity=u32::try_from(pixels.len()).ok()?;let need=quality.required_bytes(pitch,W,H)?;(need<=capacity).then_some(VideoTextureTarget{ptr:pixels.as_mut_ptr()as usize,pitch,capacity,quality})}).map_err(anyhow::Error::msg)?.context("invalid texture target")?;
   targets.push(target);
 }
 res.output.set_targets(targets);Ok(res)
}
fn mask(data:&[u8])->u32{let mut m=0;for i in 0..data.len().saturating_sub(3){if data[i..i+3]==[0,0,1]{m|=1u32<<(data[i+3]&31);}}m}
#[derive(Clone,Copy)]struct Score{profile:Profile,fps:u64,mean:u64,p95:u64,p99:u64,coverage:u64,eligible:bool}
fn memory(r:&mut Report)->Result<()>{
 unsafe{let mut m:vitasdk_sys::SceKernelFreeMemorySizeInfo=std::mem::zeroed();m.size=std::mem::size_of_val(&m)as i32;let rc=vitasdk_sys::sceKernelGetFreeMemorySize(&mut m);writeln!(r,"MEMORY rc={rc} user={} cdram={} phycont={}",m.size_user,m.size_cdram,m.size_phycont)?;}
 Ok(())
}
fn retire(c:&mut Canvas<Window>){c.set_draw_color(Color::BLACK);c.clear();c.present();std::thread::sleep(Duration::from_millis(70));}
fn run_case(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report,profile:Profile,fps:u64,seconds:u64,burst:bool,home:bool,hud:&mut Hud,idx:usize,count:usize)->Result<Score>{
 use crate::floor_policy as cfg;
 cfg::configure(profile.mode,profile.fast,profile.slow);
 let source:&[u8]=match (fps,burst){(60,false)=>include_bytes!("../../lab-fixtures/single.aupack"),(30,false)=>include_bytes!("../../lab-fixtures/vui30.aupack"),(60,true)=>include_bytes!("../../lab-fixtures/network60.aupack"),_=>include_bytes!("../../lab-fixtures/network30.aupack")};
 let fix=fixture::parse(source).map_err(anyhow::Error::msg)?;
 let masks:Vec<u32>=fix.aus.iter().map(|a|mask(a)).collect();
 let mut res=allocate(c,profile.quality)?;
 res.worker=Some(VideoDecodeWorker::spawn(DecoderConfig{decode_width:fix.w,decode_height:fix.h,output_width:W,output_height:H},res.output.clone(),home)?);
 let worker=res.worker.as_ref().unwrap();
 let start=Instant::now()+Duration::from_millis(100);let warm=10u64;let warm_at=start+Duration::from_secs(warm);let end=start+Duration::from_secs(seconds);
 let n=seconds*fps;let expected=(seconds-warm)*fps;
 let period=if fps==60{16667}else{33333};let step=if fps==60{1500}else{3000};
 let gate=if fps==60{10000}else{12000};
 let(mut next,mut accepted,mut rejects,mut skipped,mut errors,mut unmatched,mut presented,mut stalls)=(0u64,0u64,0u64,0u64,0u64,0u64,0u64,0u64);
 let(mut waiting,mut last_present,mut last_measured)=(false,None::<Instant>,None::<Instant>);
 let(mut total,mut age,mut queue,mut claim,mut gap,mut schedule)=(Hist::new(),Hist::new(),Hist::new(),Hist::new(),Hist::new(),Hist::new());
 let due=|i:u64|{let mut t=i*1_000_000/fps;if burst{let cycle=i%(fps*10);if cycle>=fps*5&&cycle<fps*5+fps/8{t=t.max((i-cycle+fps*5)*1_000_000/fps+120_000);}}start+Duration::from_micros(t)};
 let mut next_progress=start+Duration::from_secs(15);
 let mut next_hud=start;let mut last_sync=0u64;let mut last_loop=Instant::now();let mut max_loop_gap=0u64;let mut hud_cost=Hist::new();let mut sync_cost=Hist::new();
 hud.update(c,&format!("B424 | CASE {idx}/{count} | {} | {fps} FPS",profile.name),"Starting...",0.)?;
 let mut interrupted=false;
 while Instant::now()<end+Duration::from_millis(350){
  if abort(e){interrupted=true;break;}
  let loop_gap=us(last_loop.elapsed());last_loop=Instant::now();max_loop_gap=max_loop_gap.max(loop_gap);
  if Instant::now()>=next_hud{let elapsed=start.elapsed().as_secs().min(seconds);let at=Instant::now();if let Err(err)=hud.update(c,&format!("B424 | CASE {idx}/{count} | {} | {fps} FPS",profile.name),&format!("{elapsed}/{seconds}s | left {}s | {:.2} ms mean | {:.2} ms P95 | frames {presented} | errors {} | Circle: stop",seconds-elapsed,total.mean()as f64/1000.,total.pct(95)as f64/1000.,errors+cfg::PULL_ERRORS.load(Relaxed)),elapsed as f32/seconds as f32){writeln!(r,"HUD_ERROR {err:#}")?;errors+=1;break;}hud_cost.add(us(at.elapsed()));next_hud=Instant::now()+Duration::from_secs(1);}
  if next<n&&Instant::now()>=due(next){
   let i=(next%fix.aus.len()as u64)as usize;let m=masks[i];let idr=m&((1<<5)|(1<<7)|(1<<8))==((1<<5)|(1<<7)|(1<<8));
   if worker.reference_loss_pending(){worker.begin_resync();waiting=true;}
   if waiting&&!idr{skipped+=1;}else{
    if worker.submit_access_unit(fix.aus[i].to_vec(),Some(period),idr,((next+1)*step)as u32,m,idr.then_some((fix.w,fix.h)),period){accepted+=1;waiting=false;}else{rejects+=1;waiting=true;}
   }
   if next>=warm*fps{schedule.add(us(Instant::now().saturating_duration_since(due(next))));}
   next+=1;
  }
  if let Ok(mut slot)=worker.latest_result.try_lock(){if matches!(slot.take(),Some(Err(_))){errors+=1;break;}}
  if last_present.is_none_or(|at|us(at.elapsed())>=gate){
   if let Some(frame)=res.output.try_claim_latest(){
    let at=Instant::now();c.set_draw_color(Color::BLACK);c.clear();if let Err(err)=c.copy(&res.textures[frame.texture_index],None,None){writeln!(r,"RENDER_ERROR {err}")?;errors+=1;break;}let h=Instant::now();if let Err(err)=hud.draw(c){writeln!(r,"HUD_DRAW_ERROR {err:#}")?;errors+=1;break;}hud_cost.add(us(h.elapsed()));c.present();let done=Instant::now();last_present=Some(done);
    if frame.enqueued_at>=warm_at&&frame.enqueued_at<end{
     presented+=1;
     if frame.stages.verified{total.add(us(done.saturating_duration_since(frame.enqueued_at)));age.add(frame.stages.decoder_age_us);queue.add(frame.stages.queue_us);claim.add(us(at.saturating_duration_since(frame.decoded_at)));}else{unmatched+=1;}
     if let Some(prev)=last_measured{let g=us(done-prev);gap.add(g);if g>250_000{stalls+=1;writeln!(r,"STALL elapsed_s={} gap_us={g} loop_gap_max_us={max_loop_gap} last_sync_us={last_sync} pending={} rejected={rejects} skipped={skipped} decoder_age_us={} queue_us={}",start.elapsed().as_secs(),worker.pending_count(),frame.stages.decoder_age_us,frame.stages.queue_us)?;}}last_measured=Some(done);
    }
   }
  }
  if Instant::now()>=next_progress{writeln!(r,"PROGRESS elapsed_s={} accepted={accepted} rejected={rejects} presented={presented} errors={errors} mean_us={} p95_us={}",start.elapsed().as_secs(),total.mean(),total.pct(95))?;let io=Instant::now();flush(r)?;last_sync=us(io.elapsed());sync_cost.add(last_sync);next_progress+=Duration::from_secs(15);}
  if next>=n||Instant::now()<due(next){std::thread::sleep(Duration::from_micros(300));}
 }
 retire(c);drop(res);
 let pull_calls=cfg::PULL_CALLS.load(Relaxed);let pull_pictures=cfg::PULL_PICTURES.load(Relaxed);let pull_errors=cfg::PULL_ERRORS.load(Relaxed);
 let pts_errors=cfg::PTS_ERRORS.load(Relaxed);let tr=cfg::trace();
 writeln!(r,"TRACE_AU calls={} pictures={} errors={} mean_call_us={} max_call_us={} pts_errors={pts_errors} matched_lag_0_to_8plus={:?} skip_budget={} skip_busy={} skip_target={} skip_input={}",tr.au.n,tr.au.pictures,tr.au.errors,tr.au.sum_us/tr.au.n.max(1),tr.au.max_us,tr.lag,tr.skip_budget,tr.skip_busy,tr.skip_target,tr.skip_input)?;
 for (depth,bins) in tr.pull.iter().enumerate(){for (phase,b) in bins.iter().enumerate(){if b.n>0{writeln!(r,"TRACE_PULL depth={} phase_start_us={} phase_width_us=2000 calls={} pictures={} errors={} mean_call_us={} max_call_us={}",depth+1,phase*2000,b.n,b.pictures,b.errors,b.sum_us/b.n,b.max_us)?;}}}
 hud_cost.write(r,"hud_overhead")?;sync_cost.write(r,"sync_io")?;
 let coverage=presented*10000/expected.max(1);
 let eligible=!interrupted&&next==n&&errors==0&&pull_errors==0&&pts_errors==0&&unmatched==0&&rejects==0&&skipped==0&&stalls==0&&coverage>=9850&&total.n>0;
 writeln!(r,"CASE_RESULT name={} fps={fps} home={home} burst={burst} seconds={seconds} warmup_s={warm} expected={expected} attempted={next} accepted={accepted} rejected={rejects} skipped={skipped} presented={presented} verified={} unmatched={unmatched} errors={errors} pull_calls={pull_calls} pull_pictures={pull_pictures} pull_errors={pull_errors} stalls_250ms={stalls} coverage_bp={coverage} eligible={eligible} interrupted={interrupted}",profile.name,total.n)?;
 let (score_mean,score_p95,score_p99)=(total.mean(),total.pct(95),total.pct(99));
 for (name,h) in [("pipeline",total),("decoder_age",age),("queue",queue),("claim",claim),("interval",gap),("schedule_late",schedule)]{h.write(r,name)?;if name=="pipeline"{writeln!(r,"RANK_INPUT mean_us={} p95_us={} p99_us={}",h.mean(),h.pct(95),h.pct(99))?;}}
 memory(r)?;flush(r)?;
 if interrupted{bail!("user aborted");}
 Ok(Score{profile,fps,mean:score_mean,p95:score_p95,p99:score_p99,coverage,eligible})
}
fn execute(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report,profile:Profile,fps:u64,seconds:u64,burst:bool,home:bool,idx:usize,count:usize,hud:&mut Hud)->Result<Option<Score>>{
 screen(c,&format!("Case {idx}: {} / {fps} FPS",profile.name),&format!("Duration: {seconds}s | format {} | burst={burst} | home={home}",profile.quality.name()))?;
 writeln!(r,"CASE_BEGIN id={idx} profile={profile:?} fps={fps} seconds={seconds} burst={burst} home={home}")?;memory(r)?;flush(r)?;
 match run_case(c,e,r,profile,fps,seconds,burst,home,hud,idx,count){Ok(s)=>Ok(Some(s)),Err(err)=>{writeln!(r,"CASE_ERROR id={idx} {err:#}")?;flush(r)?;if err.to_string()=="user aborted"{Err(err)}else{Ok(None)}}}
}
fn winner(scores:&[Score],fps:u64,required_baselines:usize,r:&mut Report)->Result<Profile>{
 let mut v:Vec<_>=scores.iter().filter(|s|s.fps==fps&&s.eligible&&s.profile.quality==Q::LowLatency).collect();
 v.sort_by_key(|s|(s.p95,s.mean,s.p99,std::cmp::Reverse(s.coverage)));
 for (i,s) in v.iter().enumerate(){writeln!(r,"RANK fps={fps} rank={} name={} mean_us={} p95_us={} p99_us={} coverage_bp={}",i+1,s.profile.name,s.mean,s.p95,s.p99,s.coverage)?;}
 let baseline:Vec<_>=v.iter().filter(|s|s.profile.name.starts_with("baseline")).collect();
 let chosen=v.first().filter(|s|baseline.len()>=required_baselines&&baseline.iter().all(|b|s.mean+1000<=b.mean&&s.p95<=b.p95)).map_or(BASE,|s|s.profile);
 writeln!(r,"CANDIDATE fps={fps} name={} config={chosen:?} scope=offline_only baseline_required=true",chosen.name)?;flush(r)?;Ok(chosen)
}
pub fn run()->Result<()>{
 std::fs::create_dir_all(DIR)?;
 let sdl=sdl2::init().map_err(anyhow::Error::msg)?;let video=sdl.video().map_err(anyhow::Error::msg)?;
 let _=crate::input::register_vita_controller_mapping(&sdl);let gc=sdl.game_controller().map_err(anyhow::Error::msg)?;let _controller=crate::input::open_first_controller(&gc);
 let mut e=sdl.event_pump().map_err(anyhow::Error::msg)?;
 let mut c=video.window("GreenVita Floor Lab",W,H).position_centered().build()?.into_canvas().accelerated().build().map_err(anyhow::Error::msg)?;
 c.set_logical_size(W,H).map_err(anyhow::Error::msg)?;
 screen(&mut c,"Choose test mode","CROSS / A: Quick ~29 min (22 cases)\nTRIANGLE / Y: Full ~51 min (28 cases)\nCircle: exit")?;
 let quick='choose:loop{for v in e.poll_iter(){match v{Event::ControllerButtonDown{button:Button::A,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Return),..}=>break 'choose true,Event::ControllerButtonDown{button:Button::Y,..}=>break 'choose false,Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::ControllerButtonDown{button:Button::B,..}=>return Ok(()),_=>{}}}std::thread::sleep(Duration::from_millis(30));};
 unsafe{sdl2::sys::SDL_DisableScreenSaver();}
 struct Awake;impl Drop for Awake{fn drop(&mut self){unsafe{sdl2::sys::SDL_EnableScreenSaver();}}}let _awake=Awake;
 let _performance=crate::experimental::PerformanceMode::engage();crate::experimental::pin_render();
 let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
 let path=format!("{DIR}/b424-{}-{stamp}.txt",if quick{"quick"}else{"full"});
 let mut r=BufWriter::new(OpenOptions::new().create_new(true).write(true).open(&path)?);
 writeln!(r,"B424 mode={} parent=5cd20d3e6d093785366d9794f6c6b3c32b786117 renderer={} scope=offline_AU_enqueue_to_present_return_not_photon no_login=true",if quick{"QUICK"}else{"FULL"},c.info().name)?;
 unsafe{writeln!(r,"CLOCK arm={} bus={} gpu={} xbar={}",vitasdk_sys::scePowerGetArmClockFrequency(),vitasdk_sys::scePowerGetBusClockFrequency(),vitasdk_sys::scePowerGetGpuClockFrequency(),vitasdk_sys::scePowerGetGpuXbarClockFrequency())?;}flush(&mut r)?;
 let result=(||->Result<()>{
  let count=if quick{22}else{28};let mut scores=Vec::new();let mut idx=0;let mut hud=Hud::new();
  for fps in [60,30]{for profile in QUICK{idx+=1;if let Some(s)=execute(&mut c,&mut e,&mut r,profile,fps,90,false,false,idx,count,&mut hud)?{scores.push(s);}}}
  let w60=winner(&scores,60,2,&mut r)?;let w30=winner(&scores,30,2,&mut r)?;
  for fps in [60,30]{for home in [false,true]{for profile in [BASE,RECOVERY]{idx+=1;let _=execute(&mut c,&mut e,&mut r,profile,fps,60,true,home,idx,count,&mut hud)?;}}}
  if !quick{
   for home in [false,true]{for profile in [BASE,RECOVERY]{idx+=1;let _=execute(&mut c,&mut e,&mut r,profile,60,180,true,home,idx,count,&mut hud)?;}}
   for (fps,win) in [(60,w60),(30,w30)]{idx+=1;let _=execute(&mut c,&mut e,&mut r,win,fps,300,false,false,idx,count,&mut hud)?;}
  }
  writeln!(r,"SUMMARY cases_attempted={idx} clean_scored={} quick={quick} status=COMPLETE scope=offline_not_live",scores.len())?;flush(&mut r)?;Ok(())
 })();
 if let Err(err)=&result{writeln!(r,"STOP reason={err:#}")?;flush(&mut r)?;}
 screen(&mut c,if result.is_ok(){"Tests finished"}else{"Tests stopped"},&format!("Send report:\n{path}\nCircle to exit."))?;
 loop{if abort(&mut e){break;}std::thread::sleep(Duration::from_millis(50));}Ok(())
}
