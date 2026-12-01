use super::*;
use std::{collections::BTreeMap,sync::atomic::Ordering::Relaxed};
use crate::streaming::video::ultimate_raw::{self,Sweep};
use impairment::{Profile,release};
use rtc::rtp::Packet;
use bytes::Bytes;
fn status(c:&mut Canvas<Window>,ctx:&egui::Context,p:&mut SdlEguiPainter,title:&str,detail:&str)->Result<()>{screen(c,ctx,p,title,detail,0.5)}
fn attempt(r:&mut Report,label:&str,job:impl FnOnce(&mut Report)->Result<()>)->Result<()>{
 writeln!(r,"CASE_BEGIN {label}")?;flush(r)?;
 match job(r){Ok(())=>writeln!(r,"CASE_END {label} status=completed")?,Err(e) if e.to_string()=="user aborted"=>return Err(e),Err(e)=>writeln!(r,"CASE_END {label} status=failed reason={e:#}")?}
 flush(r)
}
fn retire(c:&mut Canvas<Window>)->Result<()>{c.set_draw_color(Color::BLACK);c.clear();c.present();blank()?;blank()?;blank()?;Ok(())}
fn nv_textures(c:&mut Canvas<Window>,matrix:u32)->Result<Vec<Texture>>{
 use sdl2::sys::SDL_YUV_CONVERSION_MODE::*;
 if !c.info().texture_formats.contains(&PixelFormatEnum::NV12){bail!("NV12 not advertised by renderer");}
 unsafe{sdl2::sys::SDL_SetYUVConversionMode(match matrix{0=>SDL_YUV_CONVERSION_BT601,1=>SDL_YUV_CONVERSION_BT709,_=>SDL_YUV_CONVERSION_JPEG});}
 let luma=(W*H)as usize;let mut neutral=vec![128u8;luma*3/2];neutral[..luma].fill(if matrix==2{0}else{16});
 let mut v=Vec::new();for _ in 0..3{let mut t=c.create_texture_streaming(PixelFormatEnum::NV12,W,H).map_err(anyhow::Error::msg)?;t.update(None,&neutral,W as usize).map_err(anyhow::Error::msg)?;v.push(t);}
 Ok(v)
}
fn color_probe(c:&mut Canvas<Window>,t:&mut Texture,r:&mut Report,matrix:u32)->Result<()>{
 let luma=(W*H)as usize;let mut pixels=vec![128u8;luma*3/2];
 let patches=[(16,128,128),(235,128,128),(81,90,240),(145,54,34),(41,240,110),(128,128,128)];
 for y in 0..H as usize{for x in 0..W as usize{pixels[y*W as usize+x]=patches[x/(W as usize/6)].0;}}
 for y in 0..H as usize/2{for x in (0..W as usize).step_by(2){let (_,u,v)=patches[x/(W as usize/6)];let i=luma+y*W as usize+x;pixels[i]=u;pixels[i+1]=v;}}
 t.update(None,&pixels,W as usize).map_err(anyhow::Error::msg)?;
 c.clear();c.copy(t,None,None).map_err(anyhow::Error::msg)?;
 match c.read_pixels(None,PixelFormatEnum::RGB24){Ok(buf) if buf.len()==luma*3=>{
 for (i,(y,u,v)) in patches.into_iter().enumerate(){let at=(H as usize/2*W as usize+i*W as usize/6+W as usize/12)*3;
 writeln!(r,"COLOR matrix={matrix} patch={i} yuv={y},{u},{v} rgb={},{},{}",buf[at],buf[at+1],buf[at+2])?;}
 },Ok(buf)=>writeln!(r,"COLOR_READBACK_INVALID bytes={}",buf.len())?,Err(e)=>writeln!(r,"COLOR_READBACK_UNAVAILABLE {e}")?}
 c.present();retire(c)?;flush(r)
}
struct Clocks{old:[i32;4]}
impl Clocks{
 fn current()->[i32;4]{unsafe{use vitasdk_sys::*;[scePowerGetArmClockFrequency(),scePowerGetBusClockFrequency(),scePowerGetGpuClockFrequency(),scePowerGetGpuXbarClockFrequency()]}}
 fn set(want:[i32;4])->[i32;4]{unsafe{use vitasdk_sys::*;[scePowerSetArmClockFrequency(want[0]),scePowerSetBusClockFrequency(want[1]),scePowerSetGpuClockFrequency(want[2]),scePowerSetGpuXbarClockFrequency(want[3])]}}
 fn new()->Self{Self{old:Self::current()}}
}
impl Drop for Clocks{fn drop(&mut self){let _=Self::set(self.old);}}
fn memory(r:&mut Report)->Result<()>{
 unsafe{let mut m:vitasdk_sys::SceKernelFreeMemorySizeInfo=std::mem::zeroed();m.size=std::mem::size_of_val(&m) as i32;let rc=vitasdk_sys::sceKernelGetFreeMemorySize(&mut m);writeln!(r,"MEMORY rc={rc} user={} cdram={} phycont={}",m.size_user,m.size_cdram,m.size_phycont)?;}Ok(())
}
// Fragment Annex-B into single NAL / FU-A packets, maintaining sequence numbers.
fn packetize(au:&[u8])->Vec<Bytes>{
 let mut starts=Vec::new();let mut i=0;
 while i+3<=au.len(){if au[i..].starts_with(&[0,0,0,1]){starts.push((i,i+4));i+=4;}else if au[i..].starts_with(&[0,0,1]){starts.push((i,i+3));i+=3;}else{i+=1;}}
 let mut out=Vec::new();
 for (k,&(_,n)) in starts.iter().enumerate(){let end=starts.get(k+1).map_or(au.len(),|x|x.0);if n>=end{continue;}let nal=&au[n..end];
 if nal.len()<=1100{out.push(Bytes::copy_from_slice(nal));}else{
 let parts=(nal.len()-1).div_ceil(1098);for (j,chunk) in nal[1..].chunks(1098).enumerate(){let mut p=Vec::with_capacity(chunk.len()+2);p.push((nal[0]&0xe0)|28);p.push((nal[0]&31)|if j==0{0x80}else{0}|if j+1==parts{0x40}else{0});p.extend_from_slice(chunk);out.push(Bytes::from(p));}
 }}
 out
}
fn rtp_replay(c:&mut Canvas<Window>,ts:&mut [Texture],e:&mut sdl2::EventPump,r:&mut Report,fps:u64,profile:Profile,grace:u64)->Result<()>{
 retire(c)?;
 let bytes:&[u8]=if fps==60{include_bytes!("../../lab-fixtures/network60.aupack")}else{include_bytes!("../../lab-fixtures/network30.aupack")};
 let f=fixture::parse(bytes).map_err(anyhow::Error::msg)?;
 let mut targets=Vec::new();for t in ts.iter_mut(){targets.push(t.with_lock(None,|p,pitch|VideoTextureTarget{ptr:p.as_mut_ptr()as usize,pitch:pitch as u32,capacity:p.len() as u32}).map_err(anyhow::Error::msg)?);}
 let output=Arc::new(DirectVideoOutput::new(W,H));let worker=VideoDecodeWorker::spawn(DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:W,output_height:H},output.clone())?;output.set_targets(targets);
 let guard=ReplayGuard{output,worker:Some(worker)};let worker=guard.worker.as_ref().unwrap();
 let mut rtp=crate::api::streaming::rtc::rtp::VideoRtp::new();rtp.set_reorder_grace_ms(grace);
 let mut packets=Vec::new();let mut seq=0u64;let mut lost=0;let mut retried=0;let n=240usize;
 for i in 0..n{let parts=packetize(f.aus[i%120]);let len=parts.len();for (j,payload) in parts.into_iter().enumerate(){
 let due=target_us(i,fps)+j as u64*30;let ordinal=seq;seq+=1;
 if let Some((when,retry))=release(profile,ordinal,due,target_us(100,fps)){
 if retry{retried+=1;}let mut p=Packet::default();p.header.sequence_number=ordinal as u16;p.header.timestamp=((i+1)as u64*90_000/fps)as u32;p.header.marker=j+1==len;p.header.payload_type=96;p.header.ssrc=1;p.payload=payload;packets.push((when,ordinal,p));
 }else{lost+=1;}
 }}
 packets.sort_unstable_by_key(|x|(x.0,x.1));let mut it=packets.into_iter().peekable();
 let start=Instant::now()+Duration::from_millis(100);let limit=start+Duration::from_micros(target_us(n,fps))+Duration::from_secs(1);
 let mut received=0;let mut dropped=0u64;let mut requested=0;let mut errors=0;let mut presented=0;let mut verified=0;let mut total=Stats::default();let mut gap=Stats::default();let mut prev=None;
 while Instant::now()<limit{
 if abort(e){bail!("user aborted");}
 let elapsed=us(Instant::now().saturating_duration_since(start));
 let mut ask=false;for _ in 0..96{if it.peek().is_none_or(|x|x.0>elapsed){break;}
 let (_,_,p)=it.next().unwrap();let s=rtp.receive(worker,p,&mut ask);received+=1;dropped+=s.dropped as u64;}
 dropped+=rtp.expire_held(worker,&mut ask).dropped as u64;if ask{requested+=1;}
 if let Ok(mut slot)=worker.latest_result.try_lock(){if matches!(slot.take(),Some(Err(_))){errors+=1;break;}}
 if let Some(frame)=guard.output.try_claim_latest(){draw(c,&ts[frame.texture_index],presented)?;c.present();let end=Instant::now();presented+=1;
 if frame.stages.verified{verified+=1;total.add(us(end.saturating_duration_since(frame.enqueued_at)));}if let Some(t)=prev{gap.add(us(end-t));}prev=Some(end);}
 if it.peek().is_none_or(|x|x.0>us(Instant::now().saturating_duration_since(start))){std::thread::sleep(Duration::from_micros(500));}
 }
 drop(guard);let m=crate::streaming::video::metrics::snapshot();
 writeln!(r,"RTP fps={fps} profile={profile:?} grace_ms={grace} packets={seq} received={received} lost={lost} scheduled_retransmits={retried} dropped_au={dropped} keyframe_request_pumps={requested} presented={presented} verified={verified} errors={errors} replacements={} scope=real_RTP_assembler_simulated_delivery_no_RTCP_or_ICE",m.output_replacements)?;
 writeln!(r,"DIST pipeline {}",total.summary())?;writeln!(r,"DIST interval {}",gap.summary())?;flush(r)
}
pub fn run(c:&mut Canvas<Window>,ts:&mut [Texture],e:&mut sdl2::EventPump,r:&mut Report,ctx:&egui::Context,p:&mut SdlEguiPainter)->Result<()>{
 let _clock=Clocks::new();let sync_rc=set_vsync(c,0);writeln!(r,"EXTENDED_VSYNC requested=0 rc={sync_rc} flags={:#x}",c.info().flags)?;memory(r)?;
 // Phase 2. Public AVCDEC: fixed fractional delays, adaptive and two sequential pulls.
 for fps in [60,30]{
 let mut refs=BTreeMap::new();let mut cases=vec![Sweep{delay:0,floor:2,max:0,predictive:false,quality:false}];
 let delays:&[u64]=if fps==60{&[0,1000,2000,3000,4000,5000]}else{&[10_500,11_500,12_000,12_500,13_000,13_500,14_000,14_500,15_000,15_500,16_000,16_500,17_000]};
 for &delay in delays{for floor in [1,2]{cases.push(Sweep{delay,floor,max:1,predictive:false,quality:false});}}
 for delay in if fps==60{[1000,2000,3000]}else{[12_500,13_500,15_500]}{cases.push(Sweep{delay,floor:1,max:2,predictive:false,quality:false});}
 if fps==30{cases.push(Sweep{delay:13_500,floor:1,max:2,predictive:true,quality:false});}
 cases.push(Sweep{delay:0,floor:2,max:0,predictive:false,quality:true});
 for delay in if fps==60{[1000,2000,3000]}else{[12_500,13_500,15_500]}{cases.push(Sweep{delay,floor:1,max:2,predictive:false,quality:true});}
 for (i,case) in cases.into_iter().enumerate(){let label=format!("raw fps={fps} case={i}");
 status(c,ctx,p,"AVCDEC advanced",&label)?;attempt(r,&label,|r|ultimate_raw::run(r,e,fps,case,&mut refs))?;}
 }
 // Phase 3. BGR565 memory / buffering and native GXM NV12 without CPU copies.
 for count in [2,3]{for fps in [60,30]{
 retire(c)?;let label=format!("texture_count={count} fps={fps}");status(c,ctx,p,"Texture ownership",&label)?;
 attempt(r,&label,|r|replay(c,&mut ts[..count],e,r,10,fps,false))?;
 }}
 for matrix in 0..3{
 let label=format!("NV12 matrix={matrix}");status(c,ctx,p,"GXM native NV12",&label)?;
 attempt(r,&label,|r|{
 retire(c)?;let mut nv=nv_textures(c,matrix)?;color_probe(c,&mut nv[0],r,matrix)?;
 config::FORMAT.store(1,Relaxed);
 let result=(||->Result<()>{for fps in [60,30]{replay(c,&mut nv,e,r,20+matrix as i32,fps,false)?;}Ok(())})();
 config::FORMAT.store(0,Relaxed);retire(c)?;for t in nv{unsafe{t.destroy();}}result
 })?;
 }
 // Phase 4. Full RTP assembler replay: bounded deterministic conditions.
 let base=Profile{loss_per_mille:0,jitter_us:0,hiccup_us:0,retry_us:None,seed:416};
 let mut profiles=vec![base];for loss in [1,5,10,20]{for retry in [None,Some(12_000),Some(35_000)]{profiles.push(Profile{loss_per_mille:loss,retry_us:retry,..base});}}
 for jitter in [2000,5000,10000,20000]{profiles.push(Profile{jitter_us:jitter,..base});}
 for hiccup in [50_000,120_000,250_000,500_000]{profiles.push(Profile{hiccup_us:hiccup,..base});}
 profiles.push(Profile{loss_per_mille:5,jitter_us:5000,hiccup_us:120_000,retry_us:Some(20_000),..base});
 for fps in [60,30]{for (i,&profile) in profiles.iter().enumerate(){for grace in [8,16,24,32,48]{
 let label=format!("RTP {fps}fps profile={i} grace={grace}");status(c,ctx,p,"Remote Play / RTP replay",&label)?;
 attempt(r,&label,|r|rtp_replay(c,ts,e,r,fps,profile,grace))?;
 }}}
 // Phase 5. Clock and affinity matrix, no automatic plugin install or unlock.
 for arm in [333,444,500]{for bus in [166,222]{for gpu in [166,222]{
 let want=[arm,bus,gpu,166];let rc=Clocks::set(want);let actual=Clocks::current();
 writeln!(r,"CLOCK_CASE requested={want:?} actual={actual:?} status={rc:?}")?;flush(r)?;
 if actual!=want||rc.iter().any(|&x|x<0){writeln!(r,"CLOCK_SKIP unsupported")?;continue;}
 for core in [0x10000,0x20000,0x40000,0x80000]{
 // Probe fourth core on a short-lived thread before requesting it on decoder.
 let probe=std::thread::spawn(move||unsafe{vitasdk_sys::sceKernelChangeThreadCpuAffinityMask(vitasdk_sys::sceKernelGetThreadId(),core)}).join().unwrap_or(-1);
 writeln!(r,"AFFINITY_PROBE mask={core:#x} rc={probe}")?;if probe<0{continue;}
 config::DECODER_CORE.store(core as u32,Relaxed);
 for mem in [1,2]{config::MEMORY.store(mem,Relaxed);
 let label=format!("clock={actual:?} core={core:#x} memory={mem}");status(c,ctx,p,"Clocks and affinity",&label)?;memory(r)?;
 attempt(r,&label,|r|replay(c,ts,e,r,30,60,false))?;
 }
 }
 }}}
 let _=Clocks::set(_clock.old);config::MEMORY.store(0,Relaxed);config::DECODER_CORE.store(0x40000,Relaxed);
 // Phase 6. Test CPU crypto/Opus independently and under actual AVCDEC replay.
 for mask in [0x10000,0x20000,0x40000,0x80000]{
 let label=format!("CPU_WORKLOAD mask={mask:#x}");status(c,ctx,p,"Crypto / audio CPU load",&label)?;
 attempt(r,&label,|r|workload::isolated(r,mask))?;
 }
 for mask in [0x10000,0x20000,0x40000,0x80000]{for kind in [1u8,2,3]{
 let label=format!("CONCURRENT_LOAD mask={mask:#x} kind={kind}");status(c,ctx,p,"Decoder with crypto/audio load",&label)?;
 attempt(r,&label,|r|{let mut load=workload::Load::start(mask,kind)?;let result=replay(c,ts,e,r,50,60,false);load.finish(r)?;result})?;
 }}
 // Phase 7. Compare catch-up floor variants with same B386 replay.
 for floor in [0,90,85,80,75,70,60]{config::FEED_PERCENT.store(floor,Relaxed);
 for fps in [60,30]{for hiccup in [false,true]{
 let label=format!("catchup_percent={floor} fps={fps} burst={hiccup}");status(c,ctx,p,"Integration / catch-up",&label)?;
 attempt(r,&label,|r|replay(c,ts,e,r,40,fps,hiccup))?;
 }}}
 config::FEED_PERCENT.store(0,Relaxed);memory(r)?;
 writeln!(r,"LIMITATIONS no physical button_to_photon measurement; no live xCloud/xHome, ICE route selection, real NACK, actual SRTP session or server bitrate; no kernel plugin installation; raw hash checks are separate from timings; no automatic production optimization selection")?;flush(r)
}
