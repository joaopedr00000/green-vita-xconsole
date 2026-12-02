//! Independent B416: display timing and production B386 decoder replay.
pub(crate) mod fixture;
pub(crate) mod stats;
pub(crate) mod config;
mod impairment;
mod extended;
pub(crate) mod color_lab;
mod workload;
use anyhow::{Context,Result,bail};
use sdl2::{event::Event,pixels::{Color,PixelFormatEnum},render::{Canvas,Texture},video::Window};
use std::{fs::{File,OpenOptions},io::{BufWriter,Write},path::Path,time::{Duration,Instant,SystemTime,UNIX_EPOCH},sync::Arc};
use crate::shell::egui_painter::SdlEguiPainter;
use crate::streaming::video::{DecoderConfig,DirectVideoOutput,VideoDecodeWorker,VideoTextureTarget};
use stats::{Stats,target_us};
const DIR:&str="ux0:data/green-vita-ultimate-lab";
const W:u32=960;const H:u32=544;
type Report=BufWriter<File>;
#[repr(C)]
struct DisplayFb{size:u32,base:*mut core::ffi::c_void,pitch:u32,pixelformat:u32,width:u32,height:u32}
#[link(name="SceDisplay_stub",kind="static")]
unsafe extern "C" {
 fn sceDisplayGetFrameBuf(p:*mut DisplayFb,sync:u32)->i32;
 fn sceDisplayGetVcount()->i32;
 fn sceDisplayWaitVblankStart()->i32;
 fn sceDisplayGetRefreshRate(p:*mut f32)->i32;
}
fn us(t:Duration)->u64{t.as_micros() as u64}
fn vc()->Option<u32>{let v=unsafe{sceDisplayGetVcount()};(v>=0).then_some(v as u32)}
fn fb()->Option<usize>{
 let mut p=DisplayFb{size:std::mem::size_of::<DisplayFb>() as u32,base:core::ptr::null_mut(),pitch:0,pixelformat:0,width:0,height:0};
 let rc=unsafe{sceDisplayGetFrameBuf(&mut p,0)};
 (rc==0&&!p.base.is_null()).then_some(p.base as usize)
}
fn blank()->Result<()>{let rc=unsafe{sceDisplayWaitVblankStart()};if rc<0{bail!("VBlank wait error {rc:#x}")}Ok(())}
fn wait_until(t:Instant){if let Some(d)=t.checked_duration_since(Instant::now()){std::thread::sleep(d);}}
pub(crate) fn flush(r:&mut Report)->Result<()>{r.flush()?;r.get_ref().sync_all()?;Ok(())}
pub(crate) fn abort(e:&mut sdl2::EventPump)->bool{
 e.poll_iter().any(|e|matches!(e,Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Escape),..}|Event::ControllerButtonDown{button:sdl2::controller::Button::B,..}))
}
fn screen(c:&mut Canvas<Window>,ctx:&egui::Context,p:&mut SdlEguiPainter,title:&str,detail:&str,progress:f32)->Result<()>{
 let out=ctx.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(960.,544.))),..Default::default()},|ctx|{
 egui::CentralPanel::default().show(ctx,|ui|{
 ui.add_space(55.);ui.heading(egui::RichText::new("GREENVITA / ULTIMATE LATENCY LAB").size(30.).color(egui::Color32::from_rgb(76,220,160)));
 ui.add_space(30.);ui.label(egui::RichText::new(title).size(30.));ui.add_space(20.);ui.label(egui::RichText::new(detail).size(21.));
 ui.add_space(25.);ui.add(egui::ProgressBar::new(progress.clamp(0.,1.)).desired_width(850.).show_percentage());
 ui.add_space(20.);ui.label("Offline test / no Xbox login / keep app in foreground");ui.label(DIR);
 });});
 let primitives=ctx.tessellate(out.shapes,out.pixels_per_point);
 c.set_draw_color(Color::RGB(10,18,23));c.clear();p.prepare(c,[W,H],out.pixels_per_point,&primitives,&out.textures_delta)?;
 p.draw_prepared(c,&out.textures_delta)?;c.present();Ok(())
}
fn create_report()->Result<(Report,String)>{
 std::fs::create_dir_all(DIR)?;
 let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
 for n in 0..1000{let name=format!("ultimate-lab-b416-{stamp}-{n:03}.txt");
 match OpenOptions::new().write(true).create_new(true).open(Path::new(DIR).join(&name)){
 Ok(f)=>return Ok((BufWriter::new(f),name)),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(e.into())
 }}
 bail!("report slots exhausted")
}
fn set_vsync(c:&mut Canvas<Window>,mode:i32)->i32{unsafe{sdl2::sys::SDL_RenderSetVSync(c.raw(),mode)}}
fn draw(c:&mut Canvas<Window>,t:&Texture,seq:usize)->Result<()>{
 c.set_draw_color(Color::BLACK);c.clear();c.copy(t,None,None).map_err(anyhow::Error::msg)?;
 // Small binary visual marker for optional external camera validation.
 for k in 0..8{c.set_draw_color(if seq&(1<<k)!=0{Color::WHITE}else{Color::BLACK});c.fill_rect(sdl2::rect::Rect::new(k*24,0,24,24)).map_err(anyhow::Error::msg)?;}
 Ok(())
}
fn fill_textures(v:&mut [Texture])->Result<()>{
 for (i,t) in v.iter_mut().enumerate(){
 t.with_lock(None,|pixels,pitch|{
 for (y,row) in pixels.chunks_mut(pitch).take(H as usize).enumerate(){
 for (x,p) in row.chunks_exact_mut(2).take(W as usize).enumerate(){
 let value=(((x/32+y/32+i as usize)%32)as u16)<<11|(((x/16+i as usize*10)%64)as u16)<<5|((y/16+i as usize*7)%32)as u16;
 p.copy_from_slice(&value.to_le_bytes());}
 }
 }).map_err(anyhow::Error::msg)?;
 }
 Ok(())
}
fn textures(c:&mut Canvas<Window>)->Result<Vec<Texture>>{
 let mut v=Vec::new();for _ in 0..3{v.push(c.create_texture_streaming(PixelFormatEnum::BGR565,W,H).map_err(anyhow::Error::msg)?);}
 fill_textures(&mut v)?;Ok(v)
}
// Continuous cases deliberately do not poll framebuffer state: polling would
// change presentation throughput. Separate isolated cases measure address changes.
fn continuous(c:&mut Canvas<Window>,ts:&[Texture],e:&mut sdl2::EventPump,r:&mut Report,mode:i32,fps:u64)->Result<()>{
 let mut call=Stats::default();let mut pipeline=Stats::default();let mut gap=Stats::default();let mut late=Stats::default();
 let mut prev=None;let n=240usize;let start=Instant::now()+Duration::from_millis(100);let v0=vc();
 for i in 0..n+30{
 if abort(e){bail!("user aborted")}
 let due=start+Duration::from_micros(target_us(i,fps));wait_until(due);let ready=Instant::now();
 draw(c,&ts[i%ts.len()],i)?;let p=Instant::now();c.present();let end=Instant::now();
 if i>=30{call.add(us(end-p));pipeline.add(us(end-ready));late.add(us(ready.saturating_duration_since(due)));if let Some(old)=prev{gap.add(us(end-old));}}
 prev=Some(end);
 }
 writeln!(r,"CONTINUOUS mode={mode} fps={fps} submitted={n} vblank_delta={:?} renderer={} scope=synthetic_texture_not_physical_scanout",vc().zip(v0).map(|(a,b)|a.wrapping_sub(b)),c.info().name)?;
 for (name,s) in [("present_call",call),("ready_to_return",pipeline),("interval",gap),("schedule_late",late)]{writeln!(r,"DIST {name} {}",s.summary())?;}flush(r)
}
fn isolated(c:&mut Canvas<Window>,ts:&[Texture],e:&mut sdl2::EventPump,r:&mut Report,mode:i32,offset:u64)->Result<()>{
 let mut phase=Stats::default();let mut calls=Stats::default();let mut switched=Stats::default();let mut after=Stats::default();
 let mut missing=0;let mut nochange=0;let mut same_vblank=0;let mut vb_delta_sum=0u64;
 for i in 0..32usize{
 if abort(e){bail!("user aborted")}
 blank()?;blank()?;blank()?;let start=Instant::now();wait_until(start+Duration::from_micros(offset));
 let old=fb();let old_v=vc();let ready=Instant::now();phase.add(us(ready-start));
 draw(c,&ts[i%ts.len()],i)?;let p=Instant::now();c.present();let returned=Instant::now();calls.add(us(returned-p));
 if let Some(before)=old{
 let limit=returned+Duration::from_millis(50);
 let mut found=None;let mut had_valid=false;
 loop{if let Some(cur)=fb(){had_valid=true;if cur!=before{found=Some(Instant::now());break;}}
 if Instant::now()>=limit{break;}std::thread::sleep(Duration::from_micros(250));}
 if let Some(t)=found{switched.add(us(t-ready));after.add(us(t.saturating_duration_since(returned)));
 if let Some((a,b))=vc().zip(old_v){let delta=a.wrapping_sub(b);vb_delta_sum+=delta as u64;if delta==0{same_vblank+=1;}}
 }else if had_valid{nochange+=1;}else{missing+=1;}
 }else{missing+=1;}
 }
 writeln!(r,"ISOLATED mode={mode} phase_requested_us={offset} trials=32 changed={} unchanged={nochange} query_unavailable={missing} same_vblank={same_vblank} vblank_delta_sum={vb_delta_sum} scope=framebuffer_address_observation_upper_bound",switched.values.len())?;
 for (name,s) in [("actual_phase",phase),("present_call",calls),("ready_to_observed_fb_change",switched),("return_to_observed_fb_change",after)]{writeln!(r,"DIST {name} {}",s.summary())?;}flush(r)
}
fn nal_mask(au:&[u8])->u32{
 let mut mask=0u32;let mut i=0;
 while i+3<au.len(){if au[i..i+3]==[0,0,1]{mask|=1u32<<(au[i+3]&31);i+=4;}else{i+=1;}}
 mask
}
struct ReplayGuard{output:Arc<DirectVideoOutput>,worker:Option<VideoDecodeWorker>}
impl Drop for ReplayGuard{fn drop(&mut self){self.output.clear_targets();drop(self.worker.take());}}
fn replay(c:&mut Canvas<Window>,ts:&mut [Texture],e:&mut sdl2::EventPump,r:&mut Report,mode:i32,fps:u64,hiccup:bool)->Result<()>{
 blank()?;blank()?;blank()?;
 let bytes:&[u8]=if fps==60{include_bytes!("../../lab-fixtures/single.aupack")}else{include_bytes!("../../lab-fixtures/vui30.aupack")};
 let fixture=fixture::parse(bytes).map_err(anyhow::Error::msg)?;
 let mut targets=Vec::new();
 for t in ts.iter_mut(){let target=t.with_lock(None,|pixels,pitch|{
 let yuv=config::nv12();
 let bpp=if config::rgba8888(){4}else{2};
 if if yuv{pitch!=W as usize||pixels.len()<pitch*H as usize*3/2}else{pitch<W as usize*bpp||pitch%bpp!=0||pixels.len()<pitch*H as usize}{return None;}
 Some(VideoTextureTarget{ptr:pixels.as_mut_ptr() as usize,pitch:pitch as u32,capacity:pixels.len() as u32})
 }).map_err(anyhow::Error::msg)?.context("invalid BGR565 target")?;targets.push(target);}
 let output=Arc::new(DirectVideoOutput::new(W,H));
 let worker=VideoDecodeWorker::spawn(DecoderConfig{decode_width:fixture.w,decode_height:fixture.h,output_width:W,output_height:H},output.clone())?;
 output.set_targets(targets);
 let guard=ReplayGuard{output,worker:Some(worker)};let worker=guard.worker.as_ref().unwrap();
 let n=if mode>=10{480usize}else{240usize};let start=Instant::now()+Duration::from_millis(100);
 let period=if fps==60{16667}else{33333};let step=if fps==60{1500u32}else{3000u32};
 let mut sent=0usize;let mut rejected=0usize;let mut waiting=false;let mut skipped=0usize;let mut presented=0usize;let mut verified=0usize;let mut err=0usize;
 let mut call=Stats::default();let mut total=Stats::default();let mut queue=Stats::default();let mut age=Stats::default();let mut gap=Stats::default();let mut previous=None;
 let mut next=0;let mut end_at=None;
 let release_at=|i:usize|{let due=start+Duration::from_micros(target_us(i,fps));if hiccup&&(100..108).contains(&i){due.max(start+Duration::from_micros(target_us(100,fps)+120_000))}else{due}};
 let limit=start+Duration::from_micros(target_us(n,fps))+Duration::from_secs(2);
 while Instant::now()<limit{
 if abort(e){bail!("user aborted")}
 // Hold complete AUs for 120ms, then release in order. This is an offline
 // AU arrival burst, not a simulation of WebRTC, packet loss or server behavior.
 if next<n{
 let release=release_at(next);
 if Instant::now()>=release{
 let index=next%fixture.aus.len();let au=fixture.aus[index];let mask=nal_mask(au);let idr=mask&((1<<5)|(1<<7)|(1<<8))==((1<<5)|(1<<7)|(1<<8));
 if waiting&&!idr{skipped+=1;}else if worker.submit_access_unit(au.to_vec(),Some(period),idr,(next as u32+1)*step,mask,idr.then_some((fixture.w,fixture.h)),period){sent+=1;waiting=false;}
 else{rejected+=1;waiting=true;}
 next+=1;
 if next==n{end_at=Some(Instant::now()+Duration::from_millis(300));}
 // Do not intentionally sleep while catch-up AUs are due.
 }
 }
 if let Ok(mut slot)=worker.latest_result.try_lock(){if matches!(slot.take(),Some(Err(_))){err+=1;break;}}
 if let Some(frame)=guard.output.try_claim_latest(){
 draw(c,&ts[frame.texture_index],presented)?;let before=Instant::now();c.present();let end=Instant::now();
 presented+=1;
 if frame.stages.verified{verified+=1;total.add(us(end.saturating_duration_since(frame.enqueued_at)));queue.add(frame.stages.queue_us);age.add(frame.stages.decoder_age_us);}
 call.add(us(end-before));if let Some(prev)=previous{gap.add(us(end-prev));}previous=Some(end);
 }
 if end_at.is_some_and(|at|Instant::now()>=at){break;}
 if next>=n || Instant::now()<release_at(next){std::thread::sleep(Duration::from_micros(500));}
 }
 drop(guard);
 let metrics=crate::streaming::video::metrics::snapshot();
 writeln!(r,"CONFIG nv12={} memory={} decoder_core={:#x} affinity_rc={} feed_percent={} texture_count={}",config::nv12(),config::memory(),config::core(),config::AFFINITY_RESULT.load(std::sync::atomic::Ordering::Relaxed) as i32,config::FEED_PERCENT.load(std::sync::atomic::Ordering::Relaxed),ts.len())?;
 writeln!(r,"REPLAY mode={mode} fps={fps} hiccup={hiccup} attempted={next} accepted={sent} rejected={rejected} skipped_until_idr={skipped} presented={presented} verified={verified} errors={err} output_replacements={} scope=offline_B386_AU_to_present_return",metrics.output_replacements)?;
 for (name,s) in [("pipeline",total),("decoder_age",age),("queue",queue),("present_call",call),("interval",gap)]{writeln!(r,"DIST {name} {}",s.summary())?;}flush(r)?;if mode>=60&&(err>0||verified==0){bail!("color replay had errors or no verified frames");}Ok(())
}
pub fn run()->Result<()>{
 let (mut r,name)=create_report()?;
 let mut hz=0f32;let refresh_rc=unsafe{sceDisplayGetRefreshRate(&mut hz)};
 writeln!(r,"GREENVITA ULTIMATE LATENCY LAB B416 base=d6fdc2dec037aaf34a9b4d4e28734bd34c65f829 refresh_hz={hz} refresh_rc={refresh_rc} display_struct_bytes={} scope=offline",std::mem::size_of::<DisplayFb>())?;
 #[cfg(target_os="vita")]unsafe{writeln!(r,"CLOCK arm={} bus={} gpu={} xbar={}",vitasdk_sys::scePowerGetArmClockFrequency(),vitasdk_sys::scePowerGetBusClockFrequency(),vitasdk_sys::scePowerGetGpuClockFrequency(),vitasdk_sys::scePowerGetGpuXbarClockFrequency())?;}
 flush(&mut r)?;
 let sdl=sdl2::init().map_err(anyhow::Error::msg)?;let _awake=workload::Awake::new();let video=sdl.video().map_err(anyhow::Error::msg)?;
 let _=crate::input::register_vita_controller_mapping(&sdl);let gc=sdl.game_controller().map_err(anyhow::Error::msg)?;let _controller=crate::input::open_first_controller(&gc);
 let mut e=sdl.event_pump().map_err(anyhow::Error::msg)?;
 let mut c=video.window("GreenVita Ultimate Lab",W,H).position_centered().build()?.into_canvas().accelerated().build()?;
 c.set_logical_size(W,H).map_err(anyhow::Error::msg)?;
 let ctx=egui::Context::default();let mut painter=SdlEguiPainter::default();
 screen(&mut c,&ctx,&mut painter,"Lab B416 / automatic tests","Full offline suite: display, decoder, NV12, RTP, cores, clocks. Circle: stop.",0.)?;
 let mut ts=textures(&mut c)?;
 let result=(||->Result<()>{
 let mut done=0usize;let count=27usize;
 // Record true default before requesting either mode.
 writeln!(r,"RENDERER_DEFAULT name={} flags={:#x}",c.info().name,c.info().flags)?;flush(&mut r)?;
 for mode in [-1,0,1]{
 let rc=if mode<0{0}else{set_vsync(&mut c,mode)};writeln!(r,"VSYNC requested={mode} rc={rc} flags={:#x}",c.info().flags)?;flush(&mut r)?;
 if rc!=0{writeln!(r,"MODE_SKIPPED requested={mode} reason=vsync_unsupported")?;flush(&mut r)?;done+=9;continue;}
 // The previous replay overwrote these three decoder output targets.
 // Stop submitting the old textures and let the display queue retire first.
 c.set_draw_color(Color::BLACK);c.clear();c.present();blank()?;blank()?;blank()?;
 fill_textures(&mut ts)?;
 for fps in [60,30]{
 screen(&mut c,&ctx,&mut painter,"Continuous presentation",&format!("Requested VSync {mode} / {fps} FPS"),done as f32/count as f32)?;
 continuous(&mut c,&ts,&mut e,&mut r,mode,fps)?;done+=1;}
 for offset in [0,4000,8000,12000]{
 screen(&mut c,&ctx,&mut painter,"VBlank phase scan",&format!("Requested VSync {mode} / offset {offset} us"),done as f32/count as f32)?;
 isolated(&mut c,&ts,&mut e,&mut r,mode,offset)?;done+=1;}
 for (fps,hiccup) in [(60,false),(30,false),(60,true)]{
 screen(&mut c,&ctx,&mut painter,"B386 decoder replay",&format!("Requested VSync {mode} / {fps} FPS / burst {hiccup}"),done as f32/count as f32)?;
 match replay(&mut c,&mut ts,&mut e,&mut r,mode,fps,hiccup){
 Ok(())=>{},Err(err) if err.to_string()=="user aborted"=>return Err(err),Err(err)=>{writeln!(r,"REPLAY_FAILED mode={mode} fps={fps} hiccup={hiccup} error={err:#}")?;flush(&mut r)?;}
 }
 done+=1;}
 }
 extended::run(&mut c,&mut ts,&mut e,&mut r,&ctx,&mut painter)?;
 Ok(())})();
 let aborted=result.is_err();
 let status=match result{Ok(())=>"SUITE FINISHED - inspect per-case results".to_string(),Err(err)=>format!("ABORTED {err:#}")};
 writeln!(r,"END {status}")?;flush(&mut r)?;
 screen(&mut c,&ctx,&mut painter,&status,&format!("Saved: {name}\nX: camera test / Circle: exit."),1.)?;
 if !aborted{workload::camera(&mut c,&mut e,&mut r)?;}
 Ok(())
}
