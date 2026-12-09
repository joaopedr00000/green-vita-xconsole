//! B449: offline production-decoder replay, separate from live GreenVita.
mod fixture;
mod report;
mod suite;
mod plan;
use report::Report;
use anyhow::{Result,Context,bail};
use sdl2::{event::Event,controller::Button,pixels::{Color,PixelFormatEnum},render::{Canvas,Texture},video::Window};
use std::{fs::OpenOptions,io::Write,sync::{Arc,atomic::Ordering::Relaxed},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
use crate::{settings::VideoQuality as Q,streaming::video::{DecoderConfig,DirectVideoOutput,VideoDecodeWorker,VideoTextureTarget},shell::egui_painter::SdlEguiPainter};
const W:u32=960;const H:u32=544;const DIR:&str="ux0:data/green-vita-30fps449-lab";
fn flush(r:&mut Report)->Result<()>{r.flush()?;Ok(())}
fn us(d:Duration)->u64{d.as_micros() as u64}
fn abort(e:&mut sdl2::EventPump)->bool{e.poll_iter().any(|v|matches!(v,Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::ControllerButtonDown{button:Button::B,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Escape),..}))}
fn screen(c:&mut Canvas<Window>,hud:&mut Hud,title:&str,detail:&str)->Result<()>{
 let ctx=&hud.ctx;let p=&mut hud.painter;
 let out=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(960.,544.))),..Default::default()},|ctx|{
  egui::CentralPanel::default().show(ctx,|ui|{ui.add_space(35.);ui.heading(egui::RichText::new("GREENVITA / AVCDEC 30FPS LAB B449").size(30.));ui.add_space(30.);ui.label(egui::RichText::new(title).size(28.));ui.add_space(22.);ui.label(egui::RichText::new(detail).size(20.));ui.add_space(22.);ui.label("Offline / no login / Circle: stop / logs saved progressively");ui.label(DIR);});
 });
 let prim=ctx.tessellate(out.shapes,out.pixels_per_point);c.set_draw_color(Color::RGB(10,18,23));c.clear();p.prepare(c,[W,H],out.pixels_per_point,&prim,&out.textures_delta)?;p.draw_prepared(c,&out.textures_delta)?;c.present();Ok(())
}
#[derive(Clone,Copy,Debug)]struct Profile{name:&'static str,mode:u64,fast:u64,slow:u64,quality:Q}
const fn p(name:&'static str,mode:u64,fast:u64,slow:u64)->Profile{Profile{name,mode,fast,slow,quality:Q::LowLatency}}
const BASE:Profile=p("baseline",0,2000,0);
const RECOVERY:Profile=p("backlog_recovery",4,2000,0);
const RECOVERY_FAST:Profile=p("backlog_recovery_45",5,2000,0);
const RECOVERY_MILD:Profile=p("backlog_recovery_75",6,2000,0);
const B426:Profile=p("b426_30_only",7,2000,0);
const Q8:Profile=p("queue8_60",8,2000,0);
const Q8_FAST:Profile=p("queue8_recovery60",9,2000,0);
const Q10_FAST:Profile=p("queue10_recovery60",10,2000,0);
const Q6_30:Profile=p("queue6_b426_30",11,2000,0);
const FAST_30:Profile=p("recovery45_30",12,2000,0);
const EARLY:Profile=p("early_present",13,2000,0);
const STABLE:Profile=Profile{name:"stable_bgr565",quality:Q::Stable,..BASE};
const NO_PULL:Profile=p("no_pull",1,2000,0);
const DEPTH_ONE:Profile=p("depth_one_poll",3,4000,12000);
fn bgr(profile:Profile)->Profile{Profile{quality:Q::Stable,..profile}}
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
#[derive(Clone,Copy)]struct Score{profile:Profile,fps:u64,mean:u64,p95:u64,p99:u64,coverage:u64,eligible:bool,recovery_max:u64,gap_max:u64}
impl Score{fn rank(self)->plan::Rank{plan::Rank{mode:self.profile.mode,mean:self.mean,p95:self.p95,p99:self.p99,coverage:self.coverage,eligible:self.eligible}}}
fn memory(r:&mut Report)->Result<()>{
 unsafe{let mut m:vitasdk_sys::SceKernelFreeMemorySizeInfo=std::mem::zeroed();m.size=std::mem::size_of_val(&m)as i32;let rc=vitasdk_sys::sceKernelGetFreeMemorySize(&mut m);writeln!(r,"MEMORY rc={rc} user={} cdram={} phycont={}",m.size_user,m.size_cdram,m.size_phycont)?;}
 Ok(())
}
fn retire(c:&mut Canvas<Window>){c.set_draw_color(Color::BLACK);c.clear();c.present();std::thread::sleep(Duration::from_millis(70));}
fn run_case(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report,profile:Profile,fps:u64,seconds:u64,burst:bool,loss:bool,home:bool,hud:&mut Hud,idx:usize,count:usize)->Result<Score>{
 use crate::floor_policy as cfg;
 cfg::configure(profile.mode,profile.fast,profile.slow);
 let short_gop=false;let show_hud=true;
 let source:&[u8]=if fps==60{include_bytes!("../../lab-fixtures/network60.aupack")}else{include_bytes!("../../lab-fixtures/network30.aupack")};
 writeln!(r,"B449_CONDITIONS hud={show_hud} gop_frames={} pull_delay_us={} recovery_pacing={} same_fixture_smooth=true",if short_gop{15}else{30},profile.fast,profile.mode==126)?;
 writeln!(r,"B449_POLICY target_submit_phase_us={} one_pending_probe={} pace30_pct={} absolute_phase=true raw_cadence_required=true",cfg::phase30(profile.mode).unwrap_or(0),cfg::phase30(profile.mode).is_some(),if matches!(profile.mode,135|137){75}else{90})?;
 let fix=fixture::parse(source).map_err(anyhow::Error::msg)?;
 let masks:Vec<u32>=fix.aus.iter().map(|a|mask(a)).collect();
 let mut res=allocate(c,profile.quality)?;
 res.worker=Some(VideoDecodeWorker::spawn(DecoderConfig{decode_width:fix.w,decode_height:fix.h,output_width:W,output_height:H},res.output.clone(),home)?);
 let worker=res.worker.as_ref().unwrap();
 let start=Instant::now()+Duration::from_millis(100);let warm=if seconds<=30{5u64}else{10u64};let warm_at=start+Duration::from_secs(warm);let end=start+Duration::from_secs(seconds);
 let mixed=plan::mixed(profile.mode);let n=plan::frame_count(seconds,fps,mixed);let expected=n-warm*fps;
 let gate=cfg::present_gate(profile.mode,fps);
 writeln!(r,"B449_TIMING mode={} pace_pct={} present_gate_us={gate} refined_reserve={} initial_reserve_us={} adaptive_pace={}",profile.mode,cfg::pace_pct(profile.mode),cfg::refined(profile.mode),if cfg::refined(profile.mode){7000}else{8500},profile.mode==119)?;
 let(mut next,mut accepted,mut rejects,mut skipped,mut errors,mut unmatched,mut presented,mut stalls)=(0u64,0u64,0u64,0u64,0u64,0u64,0u64,0u64);
 let(mut waiting,mut last_present,mut last_measured)=(false,None::<Instant>,None::<Instant>);
 let corrected=cfg::early_prepare();let mut recovery=plan::RecoveryGate::default();let mut late_window=0u64;let mut injected=0u64;let mut recovered=0u64;let mut lost_at=None::<Instant>;let mut recovery_time=Hist::new();let mut peak_pending=0usize;
 let(mut burst_latency,mut normal_latency,mut idr_wait)=(Hist::new(),Hist::new(),Hist::new());
 let(mut decode_call,mut retention,mut texture_cost,mut draw_cost,mut present_cost,mut post_idr)=(Hist::new(),Hist::new(),Hist::new(),Hist::new(),Hist::new(),Hist::new());
 let(mut tail50,mut tail100)=(0u64,0u64);let mut recovery_until=None::<u64>;let mut recovery_pace_frames=0u64;
 let(mut total,mut age,mut queue,mut claim,mut gap,mut schedule)=(Hist::new(),Hist::new(),Hist::new(),Hist::new(),Hist::new(),Hist::new());
 let due=|i:u64|start+Duration::from_micros(plan::frame(i,fps,mixed,burst).0);
 let mut next_progress=start+Duration::from_secs(if seconds<=30{5}else{15});
 let mut next_hud=start;let mut last_sync=0u64;let mut sync_seen=0u64;let mut last_loop=Instant::now();let mut max_loop_gap=0u64;let mut hud_cost=Hist::new();let mut sync_cost=Hist::new();
 hud.update(c,&format!("B449 | Group {}/1 | CASE {}/{} | {} | {fps} FPS",1,idx,count,profile.name),"Starting...",0.)?;
 let mut interrupted=false;
 let mut health=plan::Health::default();let (mut first,mut last)=(Hist::new(),Hist::new());let mut phases=[Hist::new(),Hist::new(),Hist::new()];let mut prev_period=0u64;let mut phase_mismatch=0u64;
 while Instant::now()<end+Duration::from_millis(350){
  if abort(e){interrupted=true;break;}
  let loop_gap=us(last_loop.elapsed());last_loop=Instant::now();max_loop_gap=max_loop_gap.max(loop_gap);
  if show_hud&&Instant::now()>=next_hud{let elapsed=start.elapsed().as_secs().min(seconds);let at=Instant::now();if let Err(err)=hud.update(c,&format!("B449 | Group {}/1 | CASE {}/{} | {} | {fps} FPS",1,idx,count,profile.name),&format!("{elapsed}/{seconds}s | left {}s | {:.2} ms mean | {:.2} ms P95 | frames {presented} | errors {} | Circle: stop",seconds-elapsed,total.mean()as f64/1000.,total.pct(95)as f64/1000.,errors+cfg::PULL_ERRORS.load(Relaxed)),elapsed as f32/seconds as f32){writeln!(r,"HUD_ERROR {err:#}")?;errors+=1;break;}hud_cost.add(us(at.elapsed()));next_hud=Instant::now()+Duration::from_secs(1);}
  if next<n&&Instant::now()>=due(next){
   if profile.mode==126&&recovery_until.is_some_and(|until|next>=until){cfg::set_recovery_pace(false);recovery_until=None;}
   let (_,period,rtp)=plan::frame(next,fps,mixed,burst);if period!=prev_period{writeln!(r,"CADENCE ordinal={next} period_us={period} rtp={rtp}")?;prev_period=period;}
   let i=(next%fix.aus.len()as u64)as usize;let m=masks[i];let idr=m&((1<<5)|(1<<7)|(1<<8))==((1<<5)|(1<<7)|(1<<8));
   peak_pending=peak_pending.max(worker.pending_count());
   if worker.reference_loss_pending(){if corrected{if recovery.start(true){worker.prepare_resync();}}else{worker.begin_resync();waiting=true;}}
   // Lab-only watchdog: reset at an existing clean IDR, never discard arbitrary dependent AUs.
   if idr&&cfg::watchdog()&&health.armed(us(Instant::now().saturating_duration_since(start))){let now=us(Instant::now().saturating_duration_since(start));worker.begin_resync();health.reset(now);writeln!(r,"WATCHDOG_RESET ordinal={next} elapsed_us={now} reason=sustained_decoder_age_and_depth")?;}
   // A controlled, intentionally lost non-IDR AU after warmup. Never pass
   // dependent pictures through a known broken chain; wait for complete IDR.
   let inject=loss&&next>=warm*fps&&next%(fps*10)==fps*5+1&&!idr;
   if inject{
    if profile.mode==126{cfg::set_recovery_pace(true);recovery_until=Some(next+fps*2);}
    if lost_at.is_none(){lost_at=Some(Instant::now());}else if corrected{recovery.overlaps+=1;}
    injected+=1;if corrected{if recovery.start(false){worker.prepare_resync();}}else{worker.begin_resync();waiting=true;}
    writeln!(r,"INJECT_LOSS ordinal={next} elapsed_us={} pending={}",us(start.elapsed()),worker.pending_count())?;
   }else if corrected&&!recovery.allows(idr,worker.resync_prepared()){skipped+=1;}else if !corrected&&waiting&&!idr{skipped+=1;}else{
    if worker.submit_access_unit(fix.aus[i].to_vec(),Some(period),idr,rtp,m,idr.then_some((fix.w,fix.h)),period){accepted+=1;if corrected{if recovery.waiting&&idr{if let Some(lost)=lost_at{idr_wait.add(us(lost.elapsed()));}writeln!(r,"RECOVERY_IDR_ACCEPT ordinal={next} elapsed_us={}",us(start.elapsed()))?;}if recovery.waiting&&idr&&profile.mode==126{recovery_until=Some(next+fps);}recovery.accepted(idr);}else{waiting=false;}}else{rejects+=1;if corrected{if recovery.start(true){worker.prepare_resync();}}else{worker.begin_resync();waiting=true;}}
   }
   if next>=warm*fps{schedule.add(us(Instant::now().saturating_duration_since(due(next))));}
   if profile.mode==126&&recovery_until.is_some(){recovery_pace_frames+=1;}next+=1;
  }
  if let Ok(mut slot)=worker.latest_result.try_lock(){if let Some(Err(err))=slot.take(){writeln!(r,"DECODER_ERROR elapsed_us={} pending={} reason={err}",us(start.elapsed()),worker.pending_count())?;errors+=1;break;}}
  if last_present.is_none_or(|at|us(at.elapsed())>=gate){
   if let Some(frame)=res.output.try_claim_latest(){
    let at=Instant::now();c.set_draw_color(Color::BLACK);c.clear();if let Err(err)=c.copy(&res.textures[frame.texture_index],None,None){writeln!(r,"RENDER_ERROR {err}")?;errors+=1;break;}let h=Instant::now();if show_hud{if let Err(err)=hud.draw(c){writeln!(r,"HUD_DRAW_ERROR {err:#}")?;errors+=1;break;}hud_cost.add(us(h.elapsed()));}let before_present=Instant::now();c.present();let done=Instant::now();last_present=Some(done);
    if frame.stages.verified{if let Some(at)=lost_at{if frame.enqueued_at>=at{let elapsed=us(done.saturating_duration_since(at));recovery_time.add(elapsed);recovered+=1;lost_at=None;writeln!(r,"RECOVERY_PRESENT count={recovered} elapsed_us={elapsed}")?;}}}
    if frame.enqueued_at>=warm_at&&frame.enqueued_at<end{
     presented+=1;
     if frame.stages.verified{let latency=us(done.saturating_duration_since(frame.enqueued_at));let now=us(done.saturating_duration_since(start));let enqueued=us(frame.enqueued_at.saturating_duration_since(start));health.observe(now,frame.stages.decoder_age_us,frame.stages.decoder_pending);if mixed&&enqueued%30_000_000>=10_000_000{let p=plan::phase(enqueued);let want=if p==1{30}else{60};if frame.stages.feed_cadence==want{phases[p].add(latency);}else{phase_mismatch+=1;}}health.confirm(now,enqueued,frame.stages.decoder_pending,frame.stages.decoder_age_us);if enqueued<(warm+10)*1_000_000{first.add(latency);}if enqueued>=(seconds-10)*1_000_000{last.add(latency);late_window+=1;}if (5_000_000..5_500_000).contains(&(enqueued%10_000_000)){burst_latency.add(latency);}else{normal_latency.add(latency);}decode_call.add(frame.stages.decode_us);retention.add(frame.stages.decoder_age_us.saturating_sub(frame.stages.decode_us));texture_cost.add(frame.stages.texture_us);draw_cost.add(us(before_present.saturating_duration_since(at)));present_cost.add(us(done.saturating_duration_since(before_present)));if recovery_until.is_some(){post_idr.add(latency);}if latency>=50_000{tail50+=1;}if latency>=100_000{tail100+=1;}total.add(latency);age.add(frame.stages.decoder_age_us);queue.add(frame.stages.queue_us);claim.add(us(at.saturating_duration_since(frame.decoded_at)));}else{unmatched+=1;}
     if let Some(prev)=last_measured{let g=us(done-prev);gap.add(g);if g>250_000{stalls+=1;writeln!(r,"STALL elapsed_s={} gap_us={g} loop_gap_max_us={max_loop_gap} last_completed_async_sync_us={last_sync} pending={} rejected={rejects} skipped={skipped} decoder_age_us={} queue_us={}",start.elapsed().as_secs(),worker.pending_count(),frame.stages.decoder_age_us,frame.stages.queue_us)?;}}last_measured=Some(done);
    }
   }
  }
  if Instant::now()>=next_progress{writeln!(r,"PROGRESS elapsed_s={} accepted={accepted} rejected={rejects} presented={presented} errors={errors} mean_us={} p95_us={}",start.elapsed().as_secs(),total.mean(),total.pct(95))?;flush(r)?;let (io,_,done)=r.stats();if done!=sync_seen{last_sync=io;sync_cost.add(io);sync_seen=done;}next_progress+=Duration::from_secs(if seconds<=30{5}else{15});}
  if next>=n||Instant::now()<due(next){std::thread::sleep(Duration::from_micros(300));}
 }
 retire(c);drop(res);cfg::set_recovery_pace(false);
 let pull_calls=cfg::PULL_CALLS.load(Relaxed);let pull_pictures=cfg::PULL_PICTURES.load(Relaxed);let pull_errors=cfg::PULL_ERRORS.load(Relaxed);
 let pts_errors=cfg::PTS_ERRORS.load(Relaxed);let tr=cfg::trace();
 let life=cfg::API_LIFECYCLE_ERRORS.load(Relaxed);
 writeln!(r,"API_TRACE frame_pool=PHYCONT_NC api={} config_rc={:#x} mode_rc={:#x} lowdelay_rc={:#x} codec_bytes={} frame_bytes={} split_submit_n={} split_submit_us={} split_get_n={} split_get_us={} lifecycle_errors={life}",cfg::api_name(),cfg::API_CONFIG_RC.load(Relaxed),cfg::API_MODE_RC.load(Relaxed),cfg::API_LOW_RC.load(Relaxed),cfg::API_CODEC_BYTES.load(Relaxed),cfg::API_FRAME_BYTES.load(Relaxed),cfg::API_SUBMIT_N.load(Relaxed),cfg::API_SUBMIT_US.load(Relaxed),cfg::API_GET_N.load(Relaxed),cfg::API_GET_US.load(Relaxed))?;
 writeln!(r,"TRACE_AU calls={} pictures={} errors={} mean_call_us={} max_call_us={} pts_errors={pts_errors} matched_lag_0_to_8plus={:?} skip_budget={} skip_busy={} skip_target={} skip_input={}",tr.au.n,tr.au.pictures,tr.au.errors,tr.au.sum_us/tr.au.n.max(1),tr.au.max_us,tr.lag,tr.skip_budget,tr.skip_busy,tr.skip_target,tr.skip_input)?;
 for (depth,bins) in tr.pull.iter().enumerate(){for (phase,b) in bins.iter().enumerate(){if b.n>0{writeln!(r,"TRACE_PULL depth={} phase_start_us={} phase_width_us=2000 calls={} pictures={} errors={} mean_call_us={} max_call_us={}",depth+1,phase*2000,b.n,b.pictures,b.errors,b.sum_us/b.n,b.max_us)?;}}}
 hud_cost.write(r,"hud_overhead")?;sync_cost.write(r,"async_sync_sampled")?;let (io,peak,done)=r.stats();writeln!(r,"ASYNC_REPORT last_completed_us={io} session_max_us={peak} completed_batches={done}")?;
 let coverage=presented*10000/expected.max(1);
 let completed=!interrupted&&next==n&&errors==0&&pull_errors==0&&pts_errors==0&&unmatched==0&&life==0&&total.n>0;
 writeln!(r,"RECOVERY_METRICS injected={injected} recovered={recovered} unresolved={} peak_pending={peak_pending} synthetic_loss={loss}",lost_at.is_some())?;recovery_time.write(r,"injected_loss_to_verified_present")?;idr_wait.write(r,"injected_loss_to_idr_accept")?;burst_latency.write(r,"pipeline_burst_window")?;normal_latency.write(r,"pipeline_outside_burst_window")?;
 for (name,h) in [("matched_decode_call",decode_call),("decoder_age_minus_original_call",retention),("texture",texture_cost),("render_draw_before_present",draw_cost),("present_call",present_cost),("recovery_pacing_window",post_idr)]{h.write(r,name)?;}writeln!(r,"B449_TAIL frames_ge50ms={tail50} frames_ge100ms={tail100} recovery_pace_ordinals={recovery_pace_frames}")?;
 let healthy=if mixed{let mut pass=phase_mismatch==0&&coverage>=9900&&health.peak_depth<=4&&health.max_bad_us<500_000&&health.resets==0&&last.mean()<=first.mean().saturating_add(5000)&&first.n>=540&&last.n>=540;for (i,h) in phases.iter().enumerate(){let ok=plan::phase_pass(i,h.n,h.mean(),h.pct(95),h.pct(99));pass&=ok;writeln!(r,"MIXED_PHASE index={i} n={} mean_us={} p95_us={} p99_us={} pass={ok}",h.n,h.mean(),h.pct(95),h.pct(99))?;}writeln!(r,"MIXED_CADENCE mismatch={phase_mismatch}")?;pass}else{plan::latency_pass(fps,total.mean(),total.pct(95),total.pct(99),coverage,first.mean(),last.mean(),first.n,last.n,health.max_bad_us,health.peak_depth,health.resets)};
 let loss_pass=loss&&completed&&injected==plan::expected_losses(seconds,warm)&&injected>0&&injected==recovered&&lost_at.is_none()&&recovery_time.max<=1_500_000&&rejects==0&&health.max_bad_us<500_000&&health.peak_depth<=4&&coverage>=8500&&late_window>=fps*8&&gap.max<=1_500_000&&(!corrected||(recovery.requests==injected&&recovery.accepted_idr==injected&&recovery.unexpected==0&&recovery.overlaps==0&&cfg::PREPARE_OK.load(Relaxed)==injected));
 writeln!(r,"PREPARE_TRACE corrected={corrected} requests={} unexpected={} overlaps={} idr_not_ready={} idr_accepted={} prepare_n={} prepare_ok={} prepare_max_us={} recreate_n={} recreate_max_us={} late_window_frames={late_window}",recovery.requests,recovery.unexpected,recovery.overlaps,recovery.idr_not_ready,recovery.accepted_idr,cfg::PREPARE_N.load(Relaxed),cfg::PREPARE_OK.load(Relaxed),cfg::PREPARE_MAX_US.load(Relaxed),cfg::RECREATE_N.load(Relaxed),cfg::RECREATE_MAX_US.load(Relaxed))?;
 let eligible=completed&&if loss{let (mean_limit,p95_limit,p99_limit)=if fps==30{(50_000,90_000,150_000)}else{(30_000,65_000,120_000)};loss_pass&&total.mean()<mean_limit&&total.pct(95)<=p95_limit&&total.pct(99)<=p99_limit&&last.mean()<=first.mean().saturating_add(5000)}else{rejects==0&&skipped==0&&stalls==0&&healthy};
 writeln!(r,"LOSS_PASS tested={loss} pass={loss_pass} max_recovery_us={}",recovery_time.max)?;
 writeln!(r,"LATENCY_HEALTH first10_n={} first10_mean_us={} last10_n={} last10_mean_us={} peak_decoder_depth={} decoder_age_over100={} sustained_bad_us={} watchdog_resets={} watchdog_recovered={} watchdog_pending={} latency_pass={healthy}",first.n,first.mean(),last.n,last.mean(),health.peak_depth,health.over100,health.max_bad_us,health.resets,health.recovered,health.recovery_pending)?;
 writeln!(r,"CASE_RESULT name={} fps={fps} home={home} burst={burst} seconds={seconds} warmup_s={warm} expected={expected} attempted={next} accepted={accepted} rejected={rejects} skipped={skipped} presented={presented} verified={} unmatched={unmatched} errors={errors} pull_calls={pull_calls} pull_pictures={pull_pictures} pull_errors={pull_errors} stalls_250ms={stalls} coverage_bp={coverage} completed={completed} eligible={eligible} interrupted={interrupted}",profile.name,total.n)?;
 let (score_mean,score_p95,score_p99)=(total.mean(),total.pct(95),total.pct(99));let recovery_max=recovery_time.max;let gap_max=gap.max;
 for (name,h) in [("pipeline",total),("decoder_age",age),("queue",queue),("claim",claim),("interval",gap),("schedule_late",schedule)]{h.write(r,name)?;if name=="pipeline"{writeln!(r,"RANK_INPUT mean_us={} p95_us={} p99_us={}",h.mean(),h.pct(95),h.pct(99))?;}}
 memory(r)?;flush(r)?;
 if interrupted{bail!("user aborted");}
 if !completed{bail!("invalid case: attempted={next}/{n} errors={errors} pull_errors={pull_errors} pts_errors={pts_errors} unmatched={unmatched} verified={presented}");}
 Ok(Score{profile,fps,mean:score_mean,p95:score_p95,p99:score_p99,coverage,eligible,recovery_max,gap_max})
}
fn execute(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report,profile:Profile,fps:u64,seconds:u64,burst:bool,loss:bool,home:bool,idx:usize,count:usize,hud:&mut Hud,root:&str)->Result<Option<Score>>{
 screen(c,hud,&format!("Group {}/1 | Case {}/{}: {} / {fps} FPS",1,idx,count,profile.name),&format!("Duration: {seconds}s | format {} | burst={burst} | loss={loss} | home={home}",profile.quality.name()))?;
 writeln!(r,"CASE_BEGIN id={idx} api={} profile={profile:?} fps={fps} seconds={seconds} burst={burst} loss={loss} home={home}",crate::floor_policy::api_name())?;memory(r)?;
 // Persist a small separate marker before any undocumented call. Outside timing.
 let mut marker=OpenOptions::new().create(true).truncate(true).write(true).open(format!("{root}/last-case.txt"))?;
 writeln!(marker,"B449 api={} case={idx} fps={fps} profile={} phase=before_native_init",crate::floor_policy::api_name(),profile.name)?;
 marker.sync_all()?;drop(marker);flush(r)?;
 match run_case(c,e,r,profile,fps,seconds,burst,loss,home,hud,idx,count){Ok(s)=>Ok(Some(s)),Err(err)=>{
 let cfg=&crate::floor_policy::API_CONFIG_RC;
 writeln!(r,"API_FAILURE_TRACE api={} config_rc={:#x} mode_rc={:#x} lowdelay_rc={:#x} codec_bytes={} frame_bytes={} split_submit_n={} split_get_n={} lifecycle_errors={} frame_pool=PHYCONT_NC",crate::floor_policy::api_name(),cfg.load(Relaxed),crate::floor_policy::API_MODE_RC.load(Relaxed),crate::floor_policy::API_LOW_RC.load(Relaxed),crate::floor_policy::API_CODEC_BYTES.load(Relaxed),crate::floor_policy::API_FRAME_BYTES.load(Relaxed),crate::floor_policy::API_SUBMIT_N.load(Relaxed),crate::floor_policy::API_GET_N.load(Relaxed),crate::floor_policy::API_LIFECYCLE_ERRORS.load(Relaxed))?;
 writeln!(r,"CASE_ERROR id={idx} {err:#}")?;memory(r)?;flush(r)?;Err(err)
}}
}
pub fn run()->Result<bool>{
 std::fs::create_dir_all(DIR)?;
 let sdl=sdl2::init().map_err(anyhow::Error::msg)?;let video=sdl.video().map_err(anyhow::Error::msg)?;
 let _=crate::input::register_vita_controller_mapping(&sdl);let gc=sdl.game_controller().map_err(anyhow::Error::msg)?;let _controller=crate::input::open_first_controller(&gc);
 let mut e=sdl.event_pump().map_err(anyhow::Error::msg)?;
 let mut c=video.window("GreenVita Floor Lab",W,H).position_centered().build()?.into_canvas().accelerated().build().map_err(anyhow::Error::msg)?;
 c.set_logical_size(W,H).map_err(anyhow::Error::msg)?;
 let mut hud=Hud::new();
 // Independent quick/full checkpoints; existing full suite remains compatible.
 let quick_root=format!("{DIR}/quick");
 let full_pending=suite::Suite::open(DIR)?.is_some();
 let quick_pending=suite::Suite::open(&quick_root)?.is_some();
 let detail=format!("X: Full / 29 min{}\nSquare: Quick / 4 min 35 sec{}\nCircle: exit. Keep the console awake.",if full_pending{" (resume)"}else{""},if quick_pending{" (resume)"}else{""});
 screen(&mut c,&mut hud,"30 FPS latency lab",&detail)?;
 let quick='choose:loop{
  for v in e.poll_iter(){match v{
   Event::ControllerButtonDown{button:Button::A,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Return),..}=>break 'choose false,
   Event::ControllerButtonDown{button:Button::X,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Q),..}=>break 'choose true,
   Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::ControllerButtonDown{button:Button::B,..}=>return Ok(false),_=>{}
  }}std::thread::sleep(Duration::from_millis(30));
 };
 let root=if quick{quick_root.as_str()}else{DIR};
 let state=match suite::Suite::open(root)?{Some(s)=>s,None=>suite::Suite::create(root)?};
 let Some(api)=state.next()? else {
  let path=state.finalize()?;
  screen(&mut c,&mut hud,"Suite finished",&format!("All cases accounted for (see statuses).\nSend {path}\nCircle to exit."))?;
  loop{if abort(&mut e){break;}std::thread::sleep(Duration::from_millis(50));}
  return Ok(false);
 };
 // A process that vanished during native initialization or decoding cannot
 // safely retry the same undocumented ABI automatically.
 if state.in_progress(api)?{
  screen(&mut c,&mut hud,"Previous API interrupted",&format!("Group {}/1: {:?}\nX: record interruption and continue with next group.\nCircle: exit without changing results.",api+1,plan::group(api)))?;
  'recover:loop{
   for v in e.poll_iter(){match v{
    Event::ControllerButtonDown{button:Button::A,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Return),..}=>break 'recover,
    Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::ControllerButtonDown{button:Button::B,..}=>return Ok(false),_=>{}
   }}std::thread::sleep(Duration::from_millis(30));
  }
  state.finish_group(api,"INTERRUPTED",0,0,0,"process exited without a terminal report; see partial log and marker")?;
  // Fresh process for the next API even though this launch did not initialize it.
  return Ok(true);
 }
 let (native_api,home)=plan::group(api);
 crate::floor_policy::select_api(native_api);
 unsafe{sdl2::sys::SDL_DisableScreenSaver();}
 struct Awake;impl Drop for Awake{fn drop(&mut self){unsafe{sdl2::sys::SDL_EnableScreenSaver();}}}let _awake=Awake;
 let _performance=crate::experimental::PerformanceMode::engage();crate::experimental::pin_render();
 let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
 let path=state.begin(api,stamp)?;
 let mut r=Report::new(OpenOptions::new().create_new(true).write(true).open(&path)?)?;
 writeln!(r,"B449 api={} mode={} parent=80dd522d810d88feec036b062e13ba92de00452f renderer={} scope=offline_AU_enqueue_to_present_return_not_photon no_login=true no_fallback=true frame_pool=PHYCONT_NC internal_codec_pool=PHYCONT_NC",crate::floor_policy::api_name(),if quick{"QUICK"}else{"FULL"},c.info().name)?;
 unsafe{writeln!(r,"CLOCK arm={} bus={} gpu={} xbar={}",vitasdk_sys::scePowerGetArmClockFrequency(),vitasdk_sys::scePowerGetBusClockFrequency(),vitasdk_sys::scePowerGetGpuClockFrequency(),vitasdk_sys::scePowerGetGpuXbarClockFrequency())?;}flush(&mut r)?;
 // One persistent painter/context across all screens; no repeated isolated decoder allocations.
 let count=if quick{plan::QUICK_TOTAL}else{plan::count(api)};let mut attempted=0usize;let mut completed=0usize;let mut strict=0usize;
 let result=(||->Result<()>{
  let mut trial=|profile:Profile,fps:u64,burst:bool,loss:bool,home:bool,seconds:u64|->Result<Score>{
   attempted+=1;
   if let Some(s)=execute(&mut c,&mut e,&mut r,profile,fps,seconds,burst,loss,home,attempted,count,&mut hud,root)?{
    completed+=1;if s.eligible{strict+=1;}
    writeln!(r,"CASE_SCORE id={attempted} profile={} delay_us={} format={} fps={} home={home} mean_us={} p95_us={} p99_us={} coverage_bp={} strict_eligible={}",s.profile.name,s.profile.fast,s.profile.quality.name(),s.fps,s.mean,s.p95,s.p99,s.coverage,s.eligible)?;flush(&mut r)?;
    return Ok(s);
   }Err(anyhow::anyhow!("case did not return a score"))
  };
  let specs=if quick{plan::quick_cases(api)}else{plan::cases(api)};let mut ranks=Vec::new();let mut scores=Vec::new();
  for spec in &specs[..plan::SCREEN]{let profile=Profile{name:spec.name,mode:spec.mode,fast:2000,slow:2000,quality:Q::LowLatency};let s=trial(profile,spec.fps,spec.burst,spec.loss,false,spec.seconds)?;ranks.push(s.rank());scores.push(s);}
  let chosen=plan::select449(ranks[0],&ranks[1..]);
  for (i,spec) in specs.iter().enumerate().skip(plan::SCREEN){let mode=if matches!(i,10|12|14|16|18){chosen}else{spec.mode};let delay=plan::delay448(mode);let profile=Profile{name:spec.name,mode,fast:delay,slow:delay,quality:Q::LowLatency};let home=matches!(i,13|14|17|18|20);scores.push(trial(profile,spec.fps,spec.burst,spec.loss,home,spec.seconds)?);}
  drop(trial);
  if quick{let smooth_pass=plan::no_regression448(scores[9].rank(),scores[10].rank());let provisional=if smooth_pass{chosen}else{103};writeln!(r,"B449_QUICK_DECISION screened_mode={chosen} smooth_pass={smooth_pass} provisional_mode={provisional} release_ready=false endurance_tested=false recovery_tested=false offline_only=true screen_candidates={ranks:?}")?;flush(&mut r)?;return Ok(());}
  let smooth_pass=plan::no_regression448(scores[9].rank(),scores[10].rank());
  let endurance_pass=plan::no_regression448(scores[11].rank(),scores[12].rank())&&(chosen==103||plan::improves449(scores[11].rank(),scores[12].rank()));
  let home_pass=plan::no_regression448(scores[13].rank(),scores[14].rank());
  let b=scores[15];let a=scores[16];let cloud_loss_pass=plan::loss_compare448(b.rank(),a.rank(),b.recovery_max,a.recovery_max,b.gap_max,a.gap_max);
  let b=scores[17];let a=scores[18];let home_loss_pass=plan::loss_compare448(b.rank(),a.rank(),b.recovery_max,a.recovery_max,b.gap_max,a.gap_max);
  let cloud60_pass=plan::guard60(scores[19].rank(),false);let home60_pass=plan::guard60(scores[20].rank(),true);
  let common=smooth_pass&&endurance_pass&&cloud60_pass&&home60_pass;
  let cloud_mode=if common&&cloud_loss_pass{chosen}else{103};let home_mode=if common&&home_pass&&home_loss_pass{chosen}else{103};
  let baseline_pass=[0usize,9,11,13,15,17,19,20].iter().all(|&i|scores[i].eligible);
  writeln!(r,"B449_DECISION screened_mode={chosen} smooth_pass={smooth_pass} endurance_pass={endurance_pass} home_pass={home_pass} cloud_loss_pass={cloud_loss_pass} home_loss_pass={home_loss_pass} cloud60_guard={cloud60_pass} home60_guard={home60_pass} baseline_pass={baseline_pass} recommended_cloud30_mode={cloud_mode} recommended_home30_mode={home_mode} cloud60_mode=128 home60_mode=126 offline_only=true release_requires_live_validation=true screen_candidates={ranks:?}")?;flush(&mut r)?;
  Ok(())
 })();
 let cancelled=result.as_ref().err().is_some_and(|e|e.to_string()=="user aborted");
 let status=if result.is_ok()&&completed==count{"COMPLETE"}else if cancelled{"PAUSED"}else{"FAILED"};
 if let Err(err)=&result{let _=writeln!(r,"STOP reason={err:#}");}
 let _=writeln!(r,"SUMMARY cases_attempted={attempted} cases_completed={completed} strict_eligible={strict} planned={count} quick={quick} status={status} scope=offline_not_live");
 let write_result=r.finish();
 if let Err(err)=write_result{screen(&mut c,&mut hud,"Report write failed",&format!("{err}\nPartial report: {path}"))?;return Err(err.into());}
 if cancelled{
  state.pause(api)?;
  screen(&mut c,&mut hud,"Suite paused","Completed groups retained. Reopen to repeat the interrupted group.\nCircle to exit.")?;
  // Do not keep drawing while backgrounded.
  return Ok(false);
 }
 let reason=result.as_ref().err().map(|e|format!("{e:#}")).unwrap_or_default();
 state.finish_group(api,status,attempted,completed,strict,&reason)?;
 if state.next()?.is_none(){
  let summary=state.finalize()?;
  screen(&mut c,&mut hud,"Suite finished",&format!("{count} planned cases; failures counted separately.\nSend report:\n{summary}\nCircle to exit."))?;
  loop{if abort(&mut e){break;}std::thread::sleep(Duration::from_millis(50));}return Ok(false);
 }
 screen(&mut c,&mut hud,&format!("Group {}/1: {status}",api+1),"Saving results and restarting for the next group...")?;
 std::thread::sleep(Duration::from_millis(800));
 Ok(true)
}
