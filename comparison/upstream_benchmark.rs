//! B456-style comparison. No I/O, allocation or percentile sort per frame.
//! Direct decoder-owned presentation only. All measured pictures are PTS matched.
use std::time::Instant;
#[cfg(target_os="vita")]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_os="vita")]
use std::io::{self, Write, BufWriter};
const WARMUP_US:u64=10_000_000;
const WINDOW_US:u64=60_000_000;
const CAP:usize=8192;
const MAX_WINDOWS:usize=32;
#[cfg(target_os="vita")]
fn log_dir()->io::Result<&'static str>{
    for dir in ["ux0:data/green-vita-comparison", "ux0:/data/green-vita-comparison"] {
        if std::fs::create_dir_all(dir).is_ok() { return Ok(dir); }
    }
    Err(io::Error::other("Cannot create comparison log directory"))
}
#[cfg(target_os="vita")]
pub(crate) fn boot_marker(){
    let result=(|| -> io::Result<()> { let dir=log_dir()?; let path=format!("{dir}/boot.txt"); crate::fs_utils::write_file_truncating(&path,b"GreenVita Compare 0.5.46 | diagnostics revision 2 | boot OK\n").map_err(io::Error::other)?; Ok(()) })();
    if let Err(e)=result { eprintln!("Comparison boot log failed: {e}"); }
}
#[cfg(not(target_os="vita"))]
pub(crate) fn boot_marker(){}
#[cfg(target_os="vita")]
fn session_marker(){
    if let Ok(dir)=log_dir(){ let path=format!("{dir}/session-start.txt"); let _=crate::fs_utils::write_file_truncating(&path,b"Decoder worker started | logs saved after each completed window and on exit\n"); }
}
#[derive(Clone,Copy,Debug)]
struct Frame { at:u64, pipe:Option<u64>, age:Option<u64>, gap:Option<u64>, call:u64, decode:u64 }
#[derive(Clone,Debug)]
struct Window { number:usize, start:u64, frames:Vec<Frame>, presented:u64, unmatched:u64, failures:u64, omitted:u64, admitted:u64, buckets:[u64;12], low_delay:bool }
impl Window {
 fn new(number:usize,start:u64,low_delay:bool)->Self{Self{number,start,frames:Vec::with_capacity(CAP),presented:0,unmatched:0,failures:0,omitted:0,admitted:0,buckets:[0;12],low_delay}}
}
#[derive(Default)]
pub(crate) struct Comparison { start:Option<Instant>, active:Option<Window>, finished:Vec<Window>, last:Option<Instant>, stopped:bool, mode_changes:u64, low_delay:Option<bool>, non_direct: u64 }
fn us(now:Instant, earlier:Instant)->u64{now.saturating_duration_since(earlier).as_micros() as u64}
fn elapsed(start:Instant,now:Instant)->u64{us(now,start)}
impl Comparison {
 pub(crate) fn new()->Self{
  #[cfg(target_os="vita")] session_marker();
  Self{finished:Vec::with_capacity(MAX_WINDOWS),..Self::default()}
 }
 pub(crate) fn reset(&mut self){self.active=None;self.start=None;self.last=None;self.low_delay=None;self.mode_changes+=1;}
 pub(crate) fn au(&mut self,now:Instant,direct:bool,low_delay:bool){
   if !direct { self.non_direct+=1;if self.start.is_some(){self.reset();}return; }
   if self.low_delay.is_some_and(|v|v!=low_delay){self.reset();}
   self.low_delay=Some(low_delay);
   self.advance(now);
   if let (Some(start),Some(w))=(self.start,self.active.as_mut()){
     let t=elapsed(start,now);if t>=w.start && t<w.start+WINDOW_US {w.admitted+=1;w.buckets[((t-w.start)/5_000_000) as usize]+=1;}
   }
 }
 fn advance(&mut self,now:Instant){
   if self.stopped{return;}
   let Some(start)=self.start else{return;};
   let t=elapsed(start,now);
   if t<WARMUP_US{return;}
   if self.active.as_ref().is_some_and(|w|t>=w.start+WINDOW_US){
      if let Some(w)=self.active.take(){
        #[cfg(target_os="vita")]
        { let checkpoint=w.clone(); let _=std::thread::Builder::new().name("comparison-log".into()).spawn(move || { let snapshot=Comparison{finished:vec![checkpoint],..Comparison::default()}; if let Err(e)=snapshot.write_logs(){eprintln!("Comparison checkpoint failed: {e}");} }); }
        self.finished.push(w);
      }
      if self.finished.len()>=MAX_WINDOWS{self.stopped=true;return;}
   }
   if self.active.is_none(){
      let base=WARMUP_US+((t-WARMUP_US)/WINDOW_US)*WINDOW_US;
      self.active=Some(Window::new(self.finished.len()+1,base,self.low_delay.unwrap_or(false)));
   }
 }
 pub(crate) fn present(&mut self,now:Instant,before:Instant,origin:Option<Instant>,ok:bool,decode:u64){
   if !ok{self.advance(now);if let Some(w)=self.active.as_mut(){w.failures+=1;}return;}
   let start=*self.start.get_or_insert(now);
   self.advance(now);
   let prev=self.last.replace(now);
   let t=elapsed(start,now);
   if let Some(w)=self.active.as_mut(){
     let gap=if w.presented==0{None}else{prev.map(|p|us(now,p))};
     w.presented+=1;
     if origin.is_none(){w.unmatched+=1;}
     if w.frames.len()<CAP{w.frames.push(Frame{at:t-w.start,pipe:origin.map(|o|us(now,o)),age:origin.map(|o|us(before,o)),gap,call:us(now,before),decode});}else{w.omitted+=1;}
   }
 }
 pub(crate) fn finish(&mut self){
   self.advance(Instant::now());
   #[cfg(target_os="vita")]
   if let Err(e)=self.write_logs(){eprintln!("B456 comparison log write failed: {e}");}
 }
 #[cfg(target_os="vita")]
 fn write_logs(&self)->io::Result<()>{
   let dir=log_dir()?;
   let epoch=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
   let mut suffix=0;
   let (path,summary)=loop{
     let p=format!("{dir}/compare-v0546-{epoch}-{suffix}.benchmark.txt");
     match std::fs::OpenOptions::new().write(true).create_new(true).open(&p){
       Ok(f)=>break(p,f),
       Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>suffix+=1,
       Err(e)=>return Err(e)
     }
   };
   let mut out=BufWriter::new(summary);
   writeln!(out,"GreenVita upstream 0.5.46 comparison | upstream=af9e4f004a7de5d96f2ef3d4dc18d57aaafff640 | method=PTS enqueue_to_successful_present_return | RGBA8888 | decoder_owned_direct | warmup_s=10 window_s=60")?;
   writeln!(out,"complete_windows={} incomplete_window_discarded={} mode_changes={} non_direct_aus={} capacity_windows={} capacity_frames={}",self.finished.len(),self.active.is_some(),self.mode_changes,self.non_direct,MAX_WINDOWS,CAP)?;
   let raw=path.replace(".benchmark.txt",".frames.csv");
   let mut csv=BufWriter::new(std::fs::File::create(raw)?);
   writeln!(csv,"window,elapsed_us,pipe_us,decoder_age_us,interval_us,present_call_us,decode_call_us")?;
   for w in &self.finished{
      let fps=w.presented as f64/60.;
      writeln!(out,"benchmark={} low_delay={} window_s=60 presented={} unmatched={} present_failures={} omitted={} fps={:.4} admitted_aus={} admitted_per_5s={:?} source_cadence=not_confirmed",w.number,w.low_delay,w.presented,w.unmatched,w.failures,w.omitted,fps,w.admitted,w.buckets)?;
      for (name,values) in [
        ("pipeline",w.frames.iter().filter_map(|f|f.pipe).collect::<Vec<_>>()),
        ("interval",w.frames.iter().filter_map(|f|f.gap).collect::<Vec<_>>()),
        ("decoder_age",w.frames.iter().filter_map(|f|f.age).collect::<Vec<_>>()),
        ("present_call",w.frames.iter().map(|f|f.call).collect::<Vec<_>>()),
        ("decode_call_current_au",w.frames.iter().map(|f|f.decode).collect::<Vec<_>>())
      ]{
        let d=distribution(values);writeln!(out,"benchmark_{name}: samples={} omitted={} min_us={} avg_us={} median_us={} p95_us={} p99_us={} max_us={}",d[0],w.omitted,d[1],d[2],d[3],d[4],d[5],d[6])?;
      }
      for f in &w.frames{
        let opt=|x:Option<u64>|x.map(|v|v.to_string()).unwrap_or_default();
        writeln!(csv,"{},{},{},{},{},{},{}",w.number,f.at,opt(f.pipe),opt(f.age),opt(f.gap),f.call,f.decode)?;
      }
   }
   out.flush()?;csv.flush()?;Ok(())
 }
}
fn distribution(mut v:Vec<u64>)->[u64;7]{
 if v.is_empty(){return [0;7];}v.sort_unstable();let n=v.len();
 let rank=|p:usize|v[(n*p).div_ceil(100)-1];
 [n as u64,v[0],v.iter().map(|x|*x as u128).sum::<u128>().checked_div(n as u128).unwrap_or(0) as u64,rank(50),rank(95),rank(99),v[n-1]]
}
#[cfg(test)]
mod tests{
 use super::*;use std::time::Duration;
 #[test]fn nearest_rank(){assert_eq!(distribution((1..=100).rev().collect()),[100,1,50,50,95,99,100]);}
 #[test]fn complete_window_only(){let t=Instant::now();let at=|s|t+Duration::from_secs(s);let mut c=Comparison::new();
 c.au(t,true,true);c.present(t,t,Some(t),true,1);
 c.au(at(10),true,true);c.present(at(10),at(10),Some(at(9)),true,2);
 c.present(at(11),at(11),None,true,3);
 c.present(at(12),at(12),None,false,4);
 c.au(at(70),true,true);let w=&c.finished[0];assert_eq!((w.presented,w.unmatched,w.failures,w.frames.len()),(2,1,1,2));assert_eq!(w.frames[0].pipe,Some(1_000_000));assert_eq!(w.frames[1].gap,Some(1_000_000));}
 #[test]fn mode_change_discards_partial(){let t=Instant::now();let mut c=Comparison::new();c.au(t,true,true);c.present(t,t,Some(t),true,1);c.au(t+Duration::from_secs(12),true,true);assert!(c.active.is_some());c.au(t+Duration::from_secs(13),false,true);assert!(c.active.is_none());assert_eq!(c.mode_changes,1);}
}
