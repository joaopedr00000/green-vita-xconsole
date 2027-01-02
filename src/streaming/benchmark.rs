//! Bounded render-thread benchmark; no per-frame I/O, sort or lock.
use std::sync::Mutex;
use std::time::Instant;
const WARMUP:u64=10;
const WINDOW:u64=60;
const CAP:usize=8192;
#[derive(Clone,Copy,Debug,Default)]
pub(crate) struct Distribution{pub count:u64,pub min:u64,pub avg:u64,pub median:u64,pub p95:u64,pub p99:u64,pub max:u64,pub omitted:u64}
#[derive(Default)]
struct Samples{values:Vec<u64>,count:u64,sum:u64,min:u64,max:u64}
impl Samples{
    fn prepare(&mut self){self.values.reserve(CAP);}
    fn add(&mut self,v:u64){self.count+=1;self.sum=self.sum.saturating_add(v);self.min=if self.count==1{v}else{self.min.min(v)};self.max=self.max.max(v);if self.values.len()<CAP{self.values.push(v);}}
    fn finish(&mut self)->Distribution{
        self.values.sort_unstable();
        let n=self.values.len();
        let rank=|p:usize|if n==0{0}else{self.values[(n*p).div_ceil(100)-1]};
        Distribution{count:self.count,min:self.min,avg:self.sum.checked_div(self.count).unwrap_or(0),median:rank(50),p95:rank(95),p99:rank(99),max:self.max,omitted:self.count.saturating_sub(n as u64)}
    }
}
#[derive(Clone,Copy,Debug,Default)]
pub(crate) struct Report{pub phase:u8,pub seconds:u64,pub mode:u8,pub profile:u8,pub cadence:u8,pub pipeline:Distribution,pub gap:Distribution,pub claim:Distribution,pub decoder_age:Distribution,pub presented:u64,pub unmatched:u64,pub direct_wakes:u64}
impl Report {
    // Compare complete 60 fps windows to the median p95/p99 from the 15
    // B471 NV12 windows. Keep incomplete, 30 fps and stalled runs distinct.
    pub(crate) fn target_verdict(&self, target_us:u64) -> &'static str {
        if self.cadence != 60 { return "OTHER_CADENCE"; }
        let p = self.pipeline;
        if self.seconds != WINDOW || self.unmatched != 0 || p.omitted != 0 ||
           p.count == 0 || p.count != self.presented || self.gap.count + 1 != p.count {
            return "INCOMPLETE";
        }
        if p.count < 3528 || self.gap.max >= 100_000 || p.max >= 100_000 ||
           p.p95 > 23_680 || p.p99 > 38_057 {
            return "UNSTABLE";
        }
        if p.median <= target_us { "PASS" } else { "ABOVE_TARGET" }
    }
}
static STATUS:Mutex<Report>=Mutex::new(Report{phase:0,seconds:0,mode:0,profile:0,cadence:0,pipeline:Distribution{count:0,min:0,avg:0,median:0,p95:0,p99:0,max:0,omitted:0},gap:Distribution{count:0,min:0,avg:0,median:0,p95:0,p99:0,max:0,omitted:0},claim:Distribution{count:0,min:0,avg:0,median:0,p95:0,p99:0,max:0,omitted:0},decoder_age:Distribution{count:0,min:0,avg:0,median:0,p95:0,p99:0,max:0,omitted:0},presented:0,unmatched:0,direct_wakes:0});
pub(crate) fn status()->Report{STATUS.lock().map(|s|*s).unwrap_or_default()}
fn publish(r:Report){if let Ok(mut s)=STATUS.lock(){*s=r;}}
#[derive(Default)]
pub(crate) struct Benchmark{key:Option<(u8,u8)>,cadence:u8,start:Option<Instant>,pipeline:Samples,gap:Samples,claim:Samples,decoder_age:Samples,presented:u64,unmatched:u64,last_status_sec:Option<u64>,done:bool,direct_wakes:u64}
impl Benchmark{
    pub(crate) fn reset(&mut self){
        if self.key.is_some(){*self=Self::default();publish(Report::default());}
    }
    pub(crate) fn tick(&mut self,now:Instant,active:bool,mode:u8,profile:u8)->Option<Report>{
        if !active{self.reset();return None;}
        if self.key!=Some((mode,profile)){
            self.reset();self.key=Some((mode,profile));
            // Allocate before playback measurement begins, never in sample collection.
            self.pipeline.prepare();self.gap.prepare();self.claim.prepare();self.decoder_age.prepare();
            publish(Report{phase:1,mode,profile,..Report::default()});
        }
        let Some(start)=self.start else{return None;};
        if self.done{
            // Following windows have no extra warm-up. Reuse allocated storage.
            self.start=now.checked_sub(std::time::Duration::from_secs(WARMUP)).or(Some(now));
            self.done=false;self.last_status_sec=None;
            self.presented=0;self.unmatched=0;self.direct_wakes=0;
            for samples in [&mut self.pipeline,&mut self.gap,&mut self.claim,&mut self.decoder_age]{samples.values.clear();samples.count=0;samples.sum=0;samples.min=0;samples.max=0;}
            return None;
        }
        let elapsed=now.saturating_duration_since(start).as_secs();
        if elapsed>=WARMUP+WINDOW{
            self.done=true;
            let report=Report{phase:3,seconds:WINDOW,mode,profile,cadence:self.cadence,pipeline:self.pipeline.finish(),gap:self.gap.finish(),claim:self.claim.finish(),decoder_age:self.decoder_age.finish(),presented:self.presented,unmatched:self.unmatched,direct_wakes:self.direct_wakes};
            publish(report);return Some(report);
        }
        if self.last_status_sec!=Some(elapsed){
            self.last_status_sec=Some(elapsed);
            publish(Report{phase:if elapsed<WARMUP{1}else{2},seconds:if elapsed<WARMUP{elapsed}else{elapsed-WARMUP},mode,profile,cadence:self.cadence,pipeline:Distribution{count:self.pipeline.count,..Distribution::default()},presented:self.presented,unmatched:self.unmatched,..Report::default()});
        }
        None
    }
    pub(crate) fn observe(&mut self,now:Instant,total:u64,gap:u64,claim:u64,direct:bool){
        self.observe_verified(now,Some(total),gap,claim,direct,0,60);
    }
    pub(crate) fn observe_verified(&mut self,now:Instant,total:Option<u64>,gap:u64,claim:u64,direct:bool,decoder_age:u64,cadence:u8){
        let Some((mode,profile))=self.key else{return;};
        // Restart even after a completed report, on the first presented AU
        // tagged with a different confirmed feed cadence. Do not mix samples.
        let cadence=if matches!(cadence,30|60){cadence}else{0};
        if self.cadence!=cadence{
            self.cadence=cadence;self.start=None;self.done=false;self.last_status_sec=None;
            self.presented=0;self.unmatched=0;self.direct_wakes=0;
            for samples in [&mut self.pipeline,&mut self.gap,&mut self.claim,&mut self.decoder_age]{samples.values.clear();samples.count=0;samples.sum=0;samples.min=0;samples.max=0;}
            publish(Report{phase:1,mode,profile,cadence,..Report::default()});
        }
        if cadence==0||self.done{return;}
        let start=*self.start.get_or_insert(now);
        let sec=now.saturating_duration_since(start).as_secs();
        if !(WARMUP..WARMUP+WINDOW).contains(&sec){return;}
        if direct{self.direct_wakes+=1;}
        self.presented+=1;
        if let Some(total)=total{self.pipeline.add(total);self.decoder_age.add(decoder_age);}else{self.unmatched+=1;}
        if self.presented>1 && gap>0{self.gap.add(gap);}
        self.claim.add(claim);
    }
}
#[cfg(test)]
mod tests{
    use super::*;use std::time::Duration;
    #[test]
    fn target_needs_verified_throughput_and_stable_tails() {
        let mut r=Report{cadence:60,seconds:60,presented:3528,
            pipeline:Distribution{count:3528,median:12_000,p95:23_680,p99:38_057,max:60_000,..Default::default()},
            gap:Distribution{count:3527,max:60_000,..Default::default()},..Default::default()};
        assert_eq!(r.target_verdict(12_000),"PASS");
        r.pipeline.median+=1;
        assert_eq!(r.target_verdict(12_000),"ABOVE_TARGET");
        assert_eq!(r.target_verdict(16_000),"PASS");
        r.pipeline.median=11_500;
        r.pipeline.p95+=1;
        assert_eq!(r.target_verdict(12_000),"UNSTABLE");
        r.pipeline.p95-=1;
        r.gap.max=100_000;
        assert_eq!(r.target_verdict(12_000),"UNSTABLE");
        r.gap.max=60_000;
        r.pipeline.count-=1;r.presented-=1;r.gap.count-=1;
        assert_eq!(r.target_verdict(12_000),"UNSTABLE");
        r.unmatched=1;
        assert_eq!(r.target_verdict(12_000),"INCOMPLETE");
        r.cadence=30;
        assert_eq!(r.target_verdict(12_000),"OTHER_CADENCE");
    }
    #[test]fn percentile_nearest_rank_and_exact_extrema(){
        let mut s=Samples::default();for n in (1..=100).rev(){s.add(n);}
        let r=s.finish();assert_eq!((r.count,r.min,r.avg,r.median,r.p95,r.p99,r.max,r.omitted),(100,1,50,50,95,99,100,0));
    }
    #[test]fn warmup_window_and_restart(){
        let t=Instant::now();let mut b=Benchmark::default();
        assert!(b.tick(t,true,2,2).is_none());b.observe(t,999,0,999,true);
        b.observe(t+Duration::from_secs(9),999,1,999,true);
        b.observe(t+Duration::from_secs(10),4,16,1,true);
        b.observe(t+Duration::from_secs(69),6,17,2,false);
        b.observe(t+Duration::from_secs(70),999,1,999,true);
        let r=b.tick(t+Duration::from_secs(70),true,2,2).unwrap();
        assert_eq!((r.pipeline.count,r.pipeline.avg,r.gap.count,r.claim.p99,r.direct_wakes),(2,5,1,2,1));
        assert!(b.tick(t+Duration::from_secs(71),true,2,2).is_none());
        b.tick(t+Duration::from_secs(72),false,2,2);assert!(b.start.is_none());
    }
    #[test]fn unmatched_frames_not_in_latency(){let t=Instant::now();let mut b=Benchmark::default();b.tick(t,true,2,2);b.observe(t,1,0,0,false);b.observe_verified(t+Duration::from_secs(11),None,16,1,false,0,60);b.observe_verified(t+Duration::from_secs(12),Some(50),16,1,false,30,60);let r=b.tick(t+Duration::from_secs(70),true,2,2).unwrap();assert_eq!((r.presented,r.unmatched,r.pipeline.count,r.pipeline.avg,r.decoder_age.avg),(2,1,1,50,30));}
    #[test]fn cadence_change_restarts_and_separates_reports(){
        let t=Instant::now();let mut b=Benchmark::default();b.tick(t,true,2,2);
        let at=|n|t+Duration::from_secs(n);
        b.observe(at(0),1,0,1,false);b.observe(at(11),999,16667,1,false);
        b.observe_verified(at(20),Some(999),33333,1,false,1,30);
        assert!(b.tick(at(70),true,2,2).is_none());
        b.observe_verified(at(31),Some(55),33333,1,false,40,30);
        let r=b.tick(at(90),true,2,2).unwrap();assert_eq!((r.cadence,r.presented,r.pipeline.avg),(30,1,55));
        b.observe(at(91),999,16667,1,false);b.observe(at(102),44,16667,1,false);
        let r=b.tick(at(161),true,2,2).unwrap();assert_eq!((r.cadence,r.presented,r.pipeline.avg),(60,1,44));
    }
    #[test]fn unknown_cadence_cannot_finish_mixed_window(){
        let t=Instant::now();let mut b=Benchmark::default();b.tick(t,true,2,2);b.observe(t,1,0,1,false);
        b.observe_verified(t+Duration::from_secs(20),Some(40),0,1,false,1,0);
        assert!(b.tick(t+Duration::from_secs(100),true,2,2).is_none());
    }
    #[test]fn continuous_same_cadence(){
        let t=Instant::now();let mut b=Benchmark::default();let at=|s|t+Duration::from_secs(s);
        b.tick(at(0),true,2,2);b.observe(at(0),99,0,1,false);
        b.observe(at(11),20,16667,1,false);assert_eq!(b.tick(at(70),true,2,2).unwrap().pipeline.avg,20);
        assert!(b.tick(at(71),true,2,2).is_none());b.observe(at(72),30,16667,1,false);
        assert_eq!(b.tick(at(131),true,2,2).unwrap().pipeline.avg,30);
    }
    #[test]fn bounded_storage(){let mut s=Samples::default();s.prepare();for n in 0..CAP+5{s.add(n as u64);}let r=s.finish();assert_eq!(r.omitted,5);assert_eq!(r.max,(CAP+4)as u64);}
}
