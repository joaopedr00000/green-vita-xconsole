//! B461 deterministic native decoder + NV12 renderer test. No network/login.
use anyhow::{Context,Result,bail,ensure};
use std::{fs::{self,File},io::Write,path::Path,sync::Arc,time::{Duration,Instant}};
use crate::streaming::video::{DecoderConfig,DirectVideoOutput,VideoDecodeWorker,HW_OUTPUT_WIDTH,HW_OUTPUT_HEIGHT};
use super::surface::VitaSurface;
const ROOT:&str="ux0:data/green-vita";
const MARKER:&str="ux0:data/green-vita/b461-offline-lab";
const REPORT:&str="ux0:data/green-vita/diagnostics-sessions/b461-offline-lab.csv";
const PHASE_SECS:u64=75;
const CAP_SECS:u64=540;
const LOSS_AT:[u64;4]=[20,35,50,65];
const IDR_DELAY:Duration=Duration::from_millis(100);
pub(crate) fn requested()->bool{Path::new(MARKER).exists()}
struct Au{bytes:Vec<u8>,mask:u32}
impl Au{fn clean_idr(&self)->bool{self.mask&((1<<5)|(1<<7)|(1<<8))==((1<<5)|(1<<7)|(1<<8))}}
fn load(fps:u32)->Result<Vec<Au>>{
    // Compile the fixtures into the executable: no Vita app0 path lookup.
    let bytes:&[u8]=match fps{
        30=>include_bytes!("../../static/lab/30.gvlab"),
        60=>include_bytes!("../../static/lab/60.gvlab"),
        _=>bail!("unsupported offline cadence")
    };
    ensure!(bytes.len()<=12*1024*1024&&bytes.get(..4)==Some(b"GVL1"),"invalid fixture");
    let mut pos=4usize;
    fn get(bytes:&[u8],pos:&mut usize)->Result<u32>{
        let end=pos.checked_add(4).context("fixture offset")?;
        let a:[u8;4]=bytes.get(*pos..end).context("truncated fixture")?.try_into()?;
        *pos=end;Ok(u32::from_le_bytes(a))
    }
    ensure!(get(&bytes,&mut pos)?==fps,"fixture cadence mismatch");
    let n=get(&bytes,&mut pos)? as usize;
    ensure!(n==fps as usize*4,"fixture length mismatch");
    let mut out=Vec::with_capacity(n);
    for _ in 0..n{
        let size=get(&bytes,&mut pos)? as usize;
        let mask=get(&bytes,&mut pos)?;
        ensure!(size>0&&size<=2*1024*1024,"invalid AU length");
        let end=pos.checked_add(size).context("fixture overflow")?;
        out.push(Au{bytes:bytes.get(pos..end).context("truncated AU")?.to_vec(),mask});
        pos=end;
    }
    ensure!(pos==bytes.len()&&out[0].clean_idr(),"fixture must begin with SPS/PPS/IDR");
    Ok(out)
}
#[derive(Default)]
struct Stats{values:Vec<u64>,sum:u64,max:u64,n:u64}
impl Stats{
    fn add(&mut self,v:u64){self.n+=1;self.sum=self.sum.saturating_add(v);self.max=self.max.max(v);if self.values.len()<8192{self.values.push(v);}}
    fn summary(&mut self)->String{
        self.values.sort_unstable();
        let rank=|p:usize|self.values.get((self.values.len()*p).div_ceil(100).saturating_sub(1)).copied().unwrap_or(0);
        format!("{},{},{},{},{},{},{}",self.n,self.sum.checked_div(self.n).unwrap_or(0),rank(50),rank(95),rank(99),self.max,self.n.saturating_sub(self.values.len() as u64))
    }
}
fn record(file:&mut File,line:&str)->Result<()>{writeln!(file,"{line}")?;file.flush()?;Ok(())}
fn cancelled(events:&mut sdl2::EventPump)->bool{
    use sdl2::{event::Event,controller::Button,keyboard::Keycode};
    events.poll_iter().any(|e|matches!(e,Event::Quit{..}|Event::ControllerButtonDown{button:Button::B,..}|Event::KeyDown{keycode:Some(Keycode::Escape),..}|Event::AppWillEnterBackground{..}))
}
fn wait_prepared(worker:&VideoDecodeWorker,events:&mut sdl2::EventPump,deadline:Instant)->Result<()>{
    while !worker.recovery_accepts(true){
        ensure!(Instant::now()<deadline,"decoder preparation timed out");
        ensure!(!cancelled(events),"lab cancelled");
        std::thread::sleep(Duration::from_millis(1));
    }Ok(())
}
struct Loss{at:Instant,ready_at:Instant,first_submit:Option<Instant>,method:u64,prepare_us:u64,kind:&'static str}
pub(crate) fn run()->Result<()>{
    fs::create_dir_all(format!("{ROOT}/diagnostics-sessions"))?;
    let _=fs::remove_file(REPORT);
    let mut file=File::create(REPORT)?;
    record(&mut file,"build,461,scope,native_worker_nv12_sdl_present_return,network,OFFLINE,synthetic_idr_delay_us,100000")?;
    record(&mut file,"status,STARTED_AUTOMATIC")?;
    file.sync_all()?;
    let result=(||->Result<()>{
        let _app_util=crate::safe_memory::AppUtil::initialize()?;
        crate::diagnostics::initialize();
        run_inner(&mut file)
    })();
    match &result{Ok(())=>{let _=record(&mut file,"status,COMPLETE");},Err(e)=>{let msg=format!("{e:#}").replace([',','\r','\n']," ");let _=record(&mut file,&format!("status,ABORTED,{msg}"));}}
    let _=file.sync_all();
    result
}
fn run_inner(file:&mut File)->Result<()>{
    ensure!(crate::streaming::video::api_internal::enabled(),"Mode80 required");
    let deadline=Instant::now()+Duration::from_secs(CAP_SECS);
    let a30=load(30)?;let a60=load(60)?;
    record(file,&format!("checkpoint,fixtures_loaded,30fps_aus,{},60fps_aus,{}",a30.len(),a60.len()))?;
    file.sync_all()?;
    crate::experimental::pin_render();
    let _perf=crate::experimental::PerformanceMode::engage();
    crate::settings::set_video_quality(crate::settings::VideoQuality::LowLatency);
    let sdl=sdl2::init().map_err(anyhow::Error::msg)?;
    let video=sdl.video().map_err(anyhow::Error::msg)?;
    crate::input::register_vita_controller_mapping(&sdl).map_err(anyhow::Error::msg)?;
    let controllers=sdl.game_controller().map_err(anyhow::Error::msg)?;
    let _controller=crate::input::open_first_controller(&controllers);
    let mut events=sdl.event_pump().map_err(anyhow::Error::msg)?;
    let mut surface=VitaSurface::new(&video)?;
    // Immediate visible launch confirmation, before any decoder initialization.
    surface.canvas.set_draw_color(sdl2::pixels::Color::RGB(12,45,37));
    surface.canvas.clear();
    surface.canvas.present();
    record(file,"checkpoint,renderer_ready")?;
    file.sync_all()?;
    let output=Arc::new(DirectVideoOutput::new(HW_OUTPUT_WIDTH,HW_OUTPUT_HEIGHT));
    let config=DecoderConfig{decode_width:1280,decode_height:720,output_width:HW_OUTPUT_WIDTH,output_height:HW_OUTPUT_HEIGHT};
    let worker=VideoDecodeWorker::spawn(config,Arc::clone(&output),false)?;
    record(file,"checkpoint,decoder_worker_ready")?;
    file.sync_all()?;
    // Explicit detach before worker/SDL destruction on all ordinary error paths.
    let result=(||->Result<()>{
        surface.attach_direct_video_output(Arc::clone(&output))?;
        ensure!(crate::experimental::texture_format()=="NV12","NV12 not available");
        record(file,"checkpoint,nv12_triple_ready")?;
        file.sync_all()?;
        record(file,"columns,phase,metric,count,avg_us,median_us,p95_us,p99_us,max_us,omitted")?;
        record(file,"loss_columns,phase,kind,method_0_full_1_fast_2_fallback,prepare_us,loss_to_present_us")?;
        let mut rtp=0u32;
        for (phase,(fps,fast)) in [(30u32,false),(30,true),(60,false),(60,true)].into_iter().enumerate(){
            ensure!(Instant::now()<deadline,"lab time cap");
            let name=match (fps,fast){(30,false)=>"30_FULL",(30,true)=>"30_FAST",(60,false)=>"60_FULL",_=>"60_FAST"};
            let aus=if fps==30{&a30}else{&a60};
            let period=if fps==30{33333u64}else{16667u64};
            worker.offline_recovery_mode(fast);
            worker.begin_resync();
            wait_prepared(&worker,&mut events,(Instant::now()+Duration::from_secs(3)).min(deadline))?;
            let _=output.claim_latest();
            // Discard the old mailbox before starting a new generation.
            if let Ok(mut slot)=worker.latest_result.lock(){*slot=None;}
            surface.reset_benchmark();
            record(file,&format!("phase_start,{name},fps,{fps},seconds,{PHASE_SECS}"))?;
            file.sync_all()?;
            let start=Instant::now();
            let end=start+Duration::from_secs(PHASE_SECS);
            let mut next=start;let mut idx=0usize;
            let mut loss:Option<Loss>=None;let mut loss_index=0usize;let mut injected=0u64;let mut extra=0u64;let mut recovered=0u64;
            let mut submitted=0u64;let mut presented=0u64;let mut unmatched=0u64;let mut queue_rejects=0u64;let mut late_slots=0u64;
            let mut pipe=Stats::default();let mut claim=Stats::default();let mut decode=Stats::default();let mut queue=Stats::default();let mut gaps=Stats::default();let mut recovery=Stats::default();
            for s in [&mut pipe,&mut claim,&mut decode,&mut queue,&mut gaps]{s.values.reserve(5000);}
            let mut last_present:Option<Instant>=None;
            while Instant::now()<end{
                ensure!(Instant::now()<deadline,"lab time cap");
                ensure!(!cancelled(&mut events),"lab cancelled");
                // Poll the real worker's mailbox so Hybrid Pull sees the same
                // consumption contract as gameplay. Any native error fails lab.
                let reply=worker.latest_result.lock().ok().and_then(|mut slot|slot.take());
                if let Some(Err(e))=reply{bail!("decoder worker: {e}");}
                let now=Instant::now();let elapsed=now.saturating_duration_since(start);
                let progress=((phase as u64*PHASE_SECS*1000+elapsed.as_millis() as u64)*960/(4*PHASE_SECS*1000)) as u32;
                if let Some((done,enqueued,c,d,q,verified))=surface.offline_present(progress)?{
                    // Old-generation output is excluded from the recovery metric.
                    if loss.as_ref().is_some_and(|l|l.first_submit.is_some_and(|t|enqueued>=t))&&verified{
                        let l=loss.take().unwrap();
                        let age=done.saturating_duration_since(l.at).as_micros() as u64;
                        recovery.add(age);recovered+=1;
                        record(file,&format!("loss,{name},{},{},{},{}",l.kind,l.method,l.prepare_us,age))?;
                    }
                    if done.saturating_duration_since(start)>=Duration::from_secs(5){
                        presented+=1;
                        if verified{pipe.add(done.saturating_duration_since(enqueued).as_micros() as u64);claim.add(c);decode.add(d);queue.add(q);}else{unmatched+=1;}
                        if let Some(at)=last_present{gaps.add(done.saturating_duration_since(at).as_micros() as u64);}
                        last_present=Some(done);
                    }
                }
                let now=Instant::now();
                // Drop one synthetic AU, invalidate the chain and withhold the
                // next valid IDR for exactly the same minimum delay in both arms.
                if loss.is_none()&&loss_index<LOSS_AT.len()&&now.saturating_duration_since(start)>=Duration::from_secs(LOSS_AT[loss_index]){
                    loss_index+=1;injected+=1;
                    worker.begin_resync();
                    loss=Some(Loss{at:now,ready_at:now+IDR_DELAY,first_submit:None,method:0,prepare_us:0,kind:"INJECTED"});
                    idx=0;next=now+IDR_DELAY;
                }
                if let Some(l)=loss.as_ref(){ensure!(now.saturating_duration_since(l.at)<Duration::from_secs(3),"recovery exceeded 3 seconds");}
                if now>=next{
                    let waiting=loss.as_ref().is_some_and(|l|l.first_submit.is_none());
                    if !waiting||worker.recovery_accepts(true){
                        let au=&aus[idx];let idr=au.clean_idr();
                        if waiting{ensure!(idr,"recovery must resume on IDR");}
                        let enqueue_at=Instant::now();
                        rtp=rtp.wrapping_add(90_000/fps);
                        let accepted=worker.submit_access_unit(au.bytes.clone(),Some(period),idr,rtp,au.mask,Some((1280,720)),period);
                        if accepted{
                            submitted+=1;
                            if let Some(l)=loss.as_mut(){if l.first_submit.is_none(){
                                l.first_submit=Some(enqueue_at);
                                let (us,method)=worker.offline_prepare_info();l.method=method;l.prepare_us=us;
                                next=enqueue_at;
                            }}
                            idx=(idx+1)%aus.len();
                            next+=Duration::from_micros(period);
                            // No giant catch-up bursts; record scheduler stalls.
                            if now.saturating_duration_since(next)>Duration::from_micros(period*2){
                                late_slots+=1;next=now+Duration::from_micros(period);
                            }
                        }else{
                            queue_rejects+=1;
                            ensure!(loss.is_none(),"queue rejected recovery IDR");
                            extra+=1;worker.begin_resync();
                            loss=Some(Loss{at:now,ready_at:now+IDR_DELAY,first_submit:None,method:0,prepare_us:0,kind:"QUEUE_FULL"});
                            idx=0;next=now+IDR_DELAY;
                        }
                    }
                }
                // Same hardware worker and texture-ready signal, no login,
                // no RTP/socket/remote encoder. Idle wait bounded to 1 ms.
                if !output.has_pending(){std::thread::sleep(Duration::from_millis(1));}
            }
            ensure!(loss.is_none(),"phase ended with unresolved recovery");
            record(file,&format!("phase_counts,{name},submitted,{submitted},presented_after_warmup,{presented},unmatched,{unmatched},injected,{injected},extra_recoveries,{extra},recovered,{recovered},queue_rejects,{queue_rejects},late_slots,{late_slots}"))?;
            for (metric,stats) in [("pipe",&mut pipe),("claim",&mut claim),("decoder_age",&mut decode),("queue",&mut queue),("interval",&mut gaps),("recovery",&mut recovery)]{
                record(file,&format!("{name},{metric},{}",stats.summary()))?;
            }
        }
        Ok(())
    })();
    surface.detach_direct_video_output();
    drop(worker);
    result
}
