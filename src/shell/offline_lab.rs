//! B461 deterministic native decoder + NV12 renderer test. No network/login.
use anyhow::{Context,Result,bail,ensure};
use std::{fs::{self,File},io::Write,path::Path,sync::Arc,time::{Duration,Instant}};
use crate::streaming::video::{DecoderConfig,DirectVideoOutput,VideoDecodeWorker,HW_OUTPUT_WIDTH,HW_OUTPUT_HEIGHT};
use super::surface::VitaSurface;
const ROOT:&str="ux0:data/green-vita";
const MARKER:&str="ux0:data/green-vita/b466-offline-lab";
const REPORT:&str="ux0:data/green-vita/diagnostics-sessions/b466-decode-lab.csv";
const WARMUP:u64=5;
const MEASURE:u64=30;
const CAP_SECS:u64=720;
pub(crate) fn requested()->bool{Path::new(MARKER).exists()}
struct Au{bytes:Vec<u8>,mask:u32}
impl Au{fn clean_idr(&self)->bool{self.mask&((1<<5)|(1<<7)|(1<<8))==((1<<5)|(1<<7)|(1<<8))}}
fn load(fps:u32,native:bool)->Result<Vec<Au>>{
    let path=if native{format!("app0:lab/native-{fps}.gvlab")}else{format!("app0:lab/{fps}.gvlab")};
    let bytes=fs::read(&path).with_context(||format!("missing packaged fixture {path}"))?;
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
// A phase uses one fresh worker and texture set. No real network or login.
pub(crate) fn run()->Result<()>{
    fs::create_dir_all(format!("{ROOT}/diagnostics-sessions"))?;
    let _=fs::remove_file(REPORT);
    let mut file=File::create(REPORT)?;
    record(&mut file,"build,466,scope,offline_AU_to_SDL_present_return,network,OFFLINE,warmup_s,5,measure_s,30")?;
    let _=fs::remove_file(MARKER);
    let result=run_inner(&mut file);
    crate::streaming::video::timing::b464_set_early_pull(false);
    match &result{Ok(())=>{let _=record(&mut file,"status,COMPLETE");},Err(e)=>{let msg=format!("{e:#}").replace([',','\r','\n']," ");let _=record(&mut file,&format!("status,ABORTED,{msg}"));}}
    file.sync_all()?;
    result
}
fn run_inner(file:&mut File)->Result<()>{
    use crate::streaming::video::metrics as metrics;
    use std::sync::atomic::Ordering::Relaxed;
    ensure!(crate::streaming::video::api_internal::enabled(),"Mode80 required");
    let deadline=Instant::now()+Duration::from_secs(CAP_SECS);
    // Load one fixture per phase to keep heap use bounded.
    crate::experimental::pin_render();
    let _perf=crate::experimental::PerformanceMode::engage();
    crate::settings::set_video_quality(crate::settings::VideoQuality::LowLatency);
    let sdl=sdl2::init().map_err(anyhow::Error::msg)?;
    let video=sdl.video().map_err(anyhow::Error::msg)?;
    crate::input::register_vita_controller_mapping(&sdl).map_err(anyhow::Error::msg)?;
    let controllers=sdl.game_controller().map_err(anyhow::Error::msg)?;
    let _controller=crate::input::open_first_controller(&controllers);
    let mut events=sdl.event_pump().map_err(anyhow::Error::msg)?;
    record(file,"counts_columns,phase,path,fps,arrival,arm,source_slots,attempted,accepted,presented_verified,presented_unmatched,deadline_met,queue_rejects,gated,late_source_slots,decoded_all_phase,output_replacements_all_phase,resyncs_all_phase")?;
    record(file,"stats_columns,phase,metric,count,avg_us,median_us,p95_us,p99_us,max_us,omitted")?;
    let mut phase=0u64;
    for home in [false,true]{
      for fps in [30u32,60]{
       for burst in [false,true]{
        // Reverse the arm order on half of cases to reduce order bias.
        let order=if home^burst{[true,false]}else{[false,true]};
        for native in order{
          ensure!(Instant::now()<deadline,"lab time cap");
          phase+=1;
          let name=format!("{}_{}_{}_{}",if home{"HOME"}else{"CLOUD"},fps,if burst{"BURST"}else{"CLEAN"},if native{"NATIVE544"}else{"720P"});
          crate::streaming::video::timing::b464_set_early_pull(false);
          let aus=load(fps,native)?;
          let (width,height)=if native{(960,544)}else{(1280,720)};
          let period=if fps==30{33333u64}else{16667u64};
          let output=Arc::new(DirectVideoOutput::new(HW_OUTPUT_WIDTH,HW_OUTPUT_HEIGHT));
          let config=DecoderConfig{decode_width:width,decode_height:height,output_width:HW_OUTPUT_WIDTH,output_height:HW_OUTPUT_HEIGHT};
          // Each phase owns its SDL renderer; unsafe SDL textures must not accumulate.
          let mut surface=VitaSurface::new(&video)?;
          let mut worker=VideoDecodeWorker::spawn(config,Arc::clone(&output),home)?;
          let result=(||->Result<()>{
            surface.attach_direct_video_output(Arc::clone(&output))?;
            ensure!(crate::experimental::texture_format()=="NV12","NV12 not available");
            worker.offline_recovery_mode(true);
            worker.begin_resync();
            wait_prepared(&worker,&mut events,(Instant::now()+Duration::from_secs(3)).min(deadline))?;
            let _=output.claim_latest();
            if let Ok(mut slot)=worker.latest_result.lock(){*slot=None;}
            let d0=metrics::METRICS.decoded.load(Relaxed);
            let r0=metrics::OUTPUT_REPLACEMENTS.load(Relaxed);
            let s0=metrics::METRICS.resyncs.load(Relaxed);
            record(file,&format!("phase_start,{name},phase,{phase}"))?;
            let start=Instant::now();
            let warm=start+Duration::from_secs(WARMUP);
            let end=warm+Duration::from_secs(MEASURE);
            let drain=end+Duration::from_secs(1);
            let total=(WARMUP+MEASURE)*u64::from(fps);
            let first_measured=WARMUP*u64::from(fps);
            let mut slot=0u64;let mut attempted=0u64;let mut accepted=0u64;
            let mut presented=0u64;let mut unmatched=0u64;let mut ontime=0u64;
            let mut rejects=0u64;let mut gated=0u64;let mut late=0u64;
            let mut waiting=false;
            let mut pipe=Stats::default();let mut claim=Stats::default();let mut decode=Stats::default();let mut queue=Stats::default();let mut gaps=Stats::default();
            for s in [&mut pipe,&mut claim,&mut decode,&mut queue,&mut gaps]{s.values.reserve(2048);}
            let mut call=Stats::default();call.values.reserve(2048);
            let mut last_present=None::<Instant>;
            while Instant::now()<drain{
              ensure!(Instant::now()<deadline,"lab time cap");
              ensure!(!cancelled(&mut events),"lab cancelled");
              if let Some(Err(e))=worker.latest_result.lock().ok().and_then(|mut x|x.take()){bail!("decoder worker: {e}");}
              let progress=((phase-1)*960/16+(Instant::now().saturating_duration_since(start).as_millis() as u64).min(35000)*960/(16*35000)) as u32;
              if let Some((done,enqueued,c,d,q,call_us,verified))=surface.offline_present(progress)?{
                if enqueued>=warm&&enqueued<end{
                  if verified{
                    presented+=1;
                    let latency=done.saturating_duration_since(enqueued).as_micros() as u64;
                    if latency<=period{ontime+=1;}
                    pipe.add(latency);claim.add(c);decode.add(d);queue.add(q);call.add(call_us);
                    if let Some(at)=last_present{gaps.add(done.saturating_duration_since(at).as_micros() as u64);}
                    last_present=Some(done);
                  }else{unmatched+=1;}
                }
              }
              let now=Instant::now();
              if slot<total&&now<end{
                // Rational source clock: no cumulative 30/60 Hz rounding drift.
                // Periodic 10 ms late arrival, followed by normal next slot.
                let nominal=start+Duration::from_micros(slot*1_000_000/u64::from(fps));
                let due=nominal+Duration::from_micros(if burst&&slot%8==3{10_000}else{0});
                if now>=due{
                  let counted=slot>=first_measured;
                  let au=&aus[slot as usize%aus.len()];
                  let idr=au.clean_idr();
                  if now.saturating_duration_since(nominal)>Duration::from_micros(period*2){
                    if counted{late+=1;}
                    if !waiting{worker.begin_resync();waiting=true;}
                  }else if waiting&&(!idr||!worker.recovery_accepts(true)){
                    if counted{gated+=1;}
                  }else{
                    let at=Instant::now();
                    let measured=at>=warm&&at<end;
                    if measured{attempted+=1;}
                    let ok=worker.submit_access_unit(au.bytes.clone(),Some(period),idr,(slot as u32).wrapping_mul(90_000/fps),au.mask,Some((width,height)),period);
                    if ok{if measured{accepted+=1;}waiting=false;}
                    else{if measured{rejects+=1;}worker.begin_resync();waiting=true;}
                  }
                  slot+=1;
                }
              }
              if !output.has_pending(){std::thread::sleep(Duration::from_micros(500));}
            }
            // Slots remaining at deadline are explicit source misses.
            late+=total.saturating_sub(slot.max(first_measured));
            record(file,&format!("counts,{name},{},{fps},{},{},{},{attempted},{accepted},{presented},{unmatched},{ontime},{rejects},{gated},{late},{},{},{}",if home{"HOME"}else{"CLOUD"},if burst{"BURST"}else{"CLEAN"},if native{"NATIVE544"}else{"720P"},MEASURE*u64::from(fps),metrics::METRICS.decoded.load(Relaxed).saturating_sub(d0),metrics::OUTPUT_REPLACEMENTS.load(Relaxed).saturating_sub(r0),metrics::METRICS.resyncs.load(Relaxed).saturating_sub(s0)))?;
            for (metric,stats) in [("pipe",&mut pipe),("claim",&mut claim),("decoder_age",&mut decode),("queue",&mut queue),("decode_call",&mut call),("interval",&mut gaps)]{
              record(file,&format!("stats,{name},{metric},{}",stats.summary()))?;
            }
            Ok(())
          })();
          surface.detach_direct_video_output();
          let stop_at=Instant::now();
          let stopped=worker.offline_stop_and_join();
          drop(worker);
          drop(surface);
          stopped?;
          record(file,&format!("phase_shutdown,{name},joined_us,{}",stop_at.elapsed().as_micros()))?;
          result?;
        }
       }
      }
    }
    Ok(())
}
