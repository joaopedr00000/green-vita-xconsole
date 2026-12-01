use super::*;
use ring::aead::{self,Aad,LessSafeKey,Nonce,UnboundKey};
use std::sync::atomic::{AtomicBool,Ordering};
use std::thread::JoinHandle;
use crate::streaming::audio::NativeOpusDecoder;
pub struct Awake;
impl Awake{pub fn new()->Self{unsafe{sdl2::sys::SDL_DisableScreenSaver();}Self}}
impl Drop for Awake{fn drop(&mut self){unsafe{sdl2::sys::SDL_EnableScreenSaver();}}}
fn pin(mask:i32)->i32{unsafe{vitasdk_sys::sceKernelChangeThreadCpuAffinityMask(vitasdk_sys::sceKernelGetThreadId(),mask)}}
fn audio_packets()->Result<Vec<&'static [u8]>>{
 let mut d:&[u8]=include_bytes!("../../lab-fixtures/audio.aupack");
 if !d.starts_with(b"GVOPUS1\0"){bail!("Opus fixture magic");}d=&d[8..];
 fn number(d:&mut &[u8])->Result<usize>{let bytes=d.get(..4).context("truncated Opus fixture")?;let n=u32::from_le_bytes(bytes.try_into().unwrap())as usize;*d=&d[4..];Ok(n)}
 let n=number(&mut d)?;if n==0||n>300{bail!("Opus fixture count");}
 let mut packets=Vec::with_capacity(n);
 for _ in 0..n{let n=number(&mut d)?;if n==0||n>1275{bail!("Opus packet length");}packets.push(d.get(..n).context("truncated Opus data")?);d=&d[n..];}
 if !d.is_empty(){bail!("Opus trailing bytes");}Ok(packets)
}
struct Engine{key:LessSafeKey,nonce:u64,buffer:Vec<u8>,decoder:NativeOpusDecoder,packets:Vec<&'static[u8]>,pcm:Vec<i16>,audio_index:usize}
impl Engine{
 fn new()->Result<Self>{let key=UnboundKey::new(&aead::AES_128_GCM,&[0x42;16]).map_err(|_|anyhow::anyhow!("AES-GCM setup"))?;
 Ok(Self{key:LessSafeKey::new(key),nonce:0,buffer:Vec::with_capacity(1216),decoder:NativeOpusDecoder::new()?,packets:audio_packets()?,pcm:vec![0;11520],audio_index:0})}
 fn crypto(&mut self)->Result<()>{
 // Known test key for local synthetic packets only. Never used by Xbox.
 let mut nonce=[0u8;12];nonce[4..].copy_from_slice(&self.nonce.to_be_bytes());self.nonce+=1;
 self.buffer.resize(1200,0x5a);self.buffer.fill(0x5a);
 self.key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce),Aad::from([0u8;12]),&mut self.buffer).map_err(|_|anyhow::anyhow!("AES-GCM seal"))?;
 let p=self.key.open_in_place(Nonce::assume_unique_for_key(nonce),Aad::from([0u8;12]),&mut self.buffer).map_err(|_|anyhow::anyhow!("AES-GCM open"))?;
 if p.len()!=1200||p.iter().any(|&b|b!=0x5a){bail!("crypto roundtrip mismatch");}Ok(())
 }
 fn audio(&mut self)->Result<usize>{
 let p=self.packets[self.audio_index%self.packets.len()];self.audio_index+=1;self.pcm.resize(11520,0);
 let n=if self.audio_index%29==0{self.decoder.conceal(960,&mut self.pcm)?}else{self.decoder.decode(p,&mut self.pcm)?};
 if n!=960{bail!("unexpected Opus sample count {n}");}
 self.pcm.truncate(n*2);let trim=crate::streaming::policy::audio_rate_trim_frames(2,true,100,60,n);
 crate::streaming::policy::shorten_stereo_pcm(&mut self.pcm,trim);std::hint::black_box(&self.pcm);Ok(n)
 }
}
struct ResultStats{rc:i32,crypto:Stats,audio:Stats,cycles:u64,late:Stats}
fn run(mask:i32,kind:u8,stop:Arc<AtomicBool>,timed:bool)->Result<ResultStats>{
 let rc=pin(mask);let mut s=ResultStats{rc,crypto:Stats::default(),audio:Stats::default(),cycles:0,late:Stats::default()};if rc<0{return Ok(s);}
 let mut engine=Engine::new()?;let start=Instant::now();
 // 20ms cycles, ~6Mbps bidirectional synthetic encryption/decryption and 20ms Opus.
 // Fixed-size distributions bound memory; concurrent cases end when video replay ends.
 while !stop.load(Ordering::Acquire)&&s.cycles<1000{
 let due=start+Duration::from_millis(20*s.cycles);
 if timed{wait_until(due);s.late.add(us(Instant::now().saturating_duration_since(due)));}
 if kind&1!=0{for _ in 0..13{let t=Instant::now();engine.crypto()?;s.crypto.add(us(t.elapsed()));}}
 if kind&2!=0{let t=Instant::now();engine.audio()?;s.audio.add(us(t.elapsed()));}
 s.cycles+=1;
 if !timed&&s.cycles>=120{break;}
 }
 Ok(s)
}
fn write(r:&mut Report,mask:i32,kind:u8,s:ResultStats,concurrent:bool)->Result<()>{
 writeln!(r,"CPU_WORKLOAD mask={mask:#x} affinity_rc={} kind={kind} cycles={} concurrent={concurrent} crypto_packets={} opus_packets={} scope=synthetic_AES_GCM_and_actual_Opus_not_SRTP",s.rc,s.cycles,s.crypto.values.len(),s.audio.values.len())?;
 for (name,v) in [("crypto_roundtrip",s.crypto),("opus_decode_plc_trim",s.audio),("cycle_late",s.late)]{writeln!(r,"DIST {name} {}",v.summary())?;}flush(r)
}
pub fn isolated(r:&mut Report,mask:i32)->Result<()>{
 for kind in [1,2,3]{let s=std::thread::spawn(move||run(mask,kind,Arc::new(AtomicBool::new(false)),false)).join().map_err(|_|anyhow::anyhow!("workload panicked"))??;write(r,mask,kind,s,false)?;}Ok(())
}
pub struct Load{stop:Arc<AtomicBool>,thread:Option<JoinHandle<Result<ResultStats>>>,mask:i32,kind:u8}
impl Load{
 pub fn start(mask:i32,kind:u8)->Result<Self>{let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();let thread=std::thread::Builder::new().name("lab-cpu-load".into()).spawn(move||run(mask,kind,flag,true))?;Ok(Self{stop,thread:Some(thread),mask,kind})}
 pub fn finish(&mut self,r:&mut Report)->Result<()>{self.stop.store(true,Ordering::Release);if let Some(t)=self.thread.take(){let s=t.join().map_err(|_|anyhow::anyhow!("workload panicked"))??;write(r,self.mask,self.kind,s,true)?;}Ok(())}
}
impl Drop for Load{fn drop(&mut self){self.stop.store(true,Ordering::Release);if let Some(t)=self.thread.take(){let _=t.join();}}}
pub fn camera(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report)->Result<()>{
 // Optional external camera test: film finger + panel. Software observation is
 // only SDL event dequeue to present return, not electrical input-to-photon.
 let mut seq=0u64;let mut active=false;
 loop{
 for event in e.poll_iter(){match event{
 Event::ControllerButtonDown{button:sdl2::controller::Button::A,..}=>{
 let at=Instant::now();let before=vc();active=true;seq+=1;
 c.set_draw_color(if seq%2==0{Color::BLACK}else{Color::WHITE});c.clear();c.present();
 writeln!(r,"CAMERA_TOGGLE seq={seq} event_to_return_us={} vblank_delta={:?}",us(at.elapsed()),vc().zip(before).map(|(a,b)|a.wrapping_sub(b)))?;flush(r)?;
 },
 Event::Quit{..}|Event::AppWillEnterBackground{..}|Event::AppDidEnterBackground{..}|Event::ControllerButtonDown{button:sdl2::controller::Button::B,..}|Event::KeyDown{keycode:Some(sdl2::keyboard::Keycode::Escape),..}=>{if active{writeln!(r,"CAMERA_END toggles={seq}")?;flush(r)?;}return Ok(());},
 _=>{}
 }}
 std::thread::sleep(Duration::from_millis(2));
 }
}
