//! B383 session archive; all filesystem operations are on the diagnostic writer.
use std::{fs::{self,File,OpenOptions},io::{self,Write},path::{Path,PathBuf}};
const RETENTION_MS:u128=2*24*60*60*1000;
const MIN_VALID_EPOCH:u128=1_577_836_800_000; // 2020-01-01, guard unset RTC
fn expired(stem:&str,now:u128)->bool{
    let Some(epoch)=stem.split('-').nth(1).and_then(|s|s.parse::<u128>().ok())else{return false;};
    now>=MIN_VALID_EPOCH && epoch>=MIN_VALID_EPOCH && now.checked_sub(epoch).is_some_and(|age|age>=RETENTION_MS)
}
const MAX_BYTES:u64=8*1024*1024;
fn number(s:&str)->bool{!s.is_empty()&&s.bytes().all(|b|b.is_ascii_digit())}
fn valid_stem(s:&str,kind:&str)->bool{
 let p:Vec<_>=s.split('-').collect();
 if p.len()!=5||p[0]!=kind{return false;}
 p[1].len()==20&&number(p[1])&&p[2].strip_prefix('s').is_some_and(|v|v.len()==6&&number(v))&&p[3].strip_prefix('b').is_some_and(number)&&p[4].strip_prefix('r').is_some_and(|v|v.len()==3&&number(v))
}
pub(crate) fn prune(dir:&Path,kind:&str,active:&str,now:u128)->io::Result<()>{
 let mut stems=Vec::new();
 for entry in fs::read_dir(dir)?{
  let entry=entry?;if !entry.file_type()?.is_file(){continue;}
  let name=entry.file_name();let Some(name)=name.to_str()else{continue;};
  let Some(stem)=name.strip_suffix(".benchmark.txt").or_else(||name.strip_suffix(".txt"))else{continue;};
  if valid_stem(stem,kind){stems.push(stem.to_owned());}
 }
 stems.sort_unstable();
 stems.dedup();
 // Preserve active files and every recent archive, including orphan benchmarks.
 // An unset or future clock never removes logs by age.
 for stem in stems{if stem==active || !expired(&stem,now){continue;}
  for suffix in [".benchmark.txt",".txt"]{
   let path=dir.join(format!("{stem}{suffix}"));
   match fs::symlink_metadata(&path){Ok(m) if m.file_type().is_file()=>fs::remove_file(path)?,Ok(_)=>{},Err(e) if e.kind()==io::ErrorKind::NotFound=>{},Err(e)=>return Err(e)}
  }
 }
 Ok(())
}
// Keep lifecycle, failures, core metrics, cadence, and 60-second benchmarks.
fn noisy_stage(stage:&str)->bool{
 matches!(stage,"decoder_call_classes"|"decoder_pacing"|"b394_integrity_window"|"b429_recovery_60"|"b393_home_catchup"|"b451_pull30_window"|"latency_lab"|"opennow_lab"|"audio_refill"|"input_metrics"|"decoder_probe_delays")
}
#[derive(Default)]
struct Totals{windows30:u64,windows60:u64,windows_other:u64,matched:u64,calls:u64,pictures:u64,empty:u64,errors:u64,skipped:u64,probes:u64,probe_pictures:u64,probe_empty:u64,probe_skipped:u64,benchmarks:u64}
fn field(s:&str,key:&str)->u64{s.split_ascii_whitespace().find_map(|v|v.split_once('=').filter(|(k,_)|*k==key).and_then(|(_,v)|v.parse().ok())).unwrap_or(0)}
impl Totals{
 fn observe(&mut self,stage:&str,result:&str){
  if stage=="decoder_cadence_window"{
   match field(result,"period_us"){27_000..=40_000=>self.windows30+=1,13_000..=20_000=>self.windows60+=1,_=>self.windows_other+=1}
   self.matched=self.matched.saturating_add(field(result,"matched"));
  }else if stage=="decoder_pull"{
   self.calls+=field(result,"calls");self.pictures+=field(result,"pictures");self.empty+=field(result,"empty");self.errors+=field(result,"errors");self.skipped+=field(result,"skipped");
   self.probes+=field(result,"probes");self.probe_pictures+=field(result,"probe_pictures");self.probe_empty+=field(result,"probe_empty");self.probe_skipped+=field(result,"probe_skipped");
  }
 }
 fn summary(&self)->String{
  let cadence=match (self.windows30>0,self.windows60>0){(true,true)=>"MIXED",(true,false)=>"30",(false,true)=>"60",_=>"UNKNOWN"};
  format!("session_summary: cadence={cadence} windows30={} windows60={} windows_other={} matched={} pull_calls={} pull_pictures={} pull_empty={} pull_errors={} pull_skipped={} probes={} probe_pictures={} probe_empty={} probe_skipped={} benchmarks={} scope=reported_windows_only",self.windows30,self.windows60,self.windows_other,self.matched,self.calls,self.pictures,self.empty,self.errors,self.skipped,self.probes,self.probe_pictures,self.probe_empty,self.probe_skipped,self.benchmarks)
 }
}
pub(crate) struct Archive{pub session:u64,stem:String,path:PathBuf,file:File,header:String,bytes:u64,limited:bool,totals:Totals}
impl Archive{
 pub fn open(dir:&Path,epoch:u128,session:u64,build:&str,header:&str)->io::Result<Self>{
  let build=build.strip_suffix("-local").unwrap_or(build);
  if !number(build)||session>999999{return Err(io::Error::new(io::ErrorKind::InvalidInput,"invalid log identity"));}
  let kind=if session==0{"boot"}else{"session"};
  for retry in 0..1000{
   let stem=format!("{kind}-{epoch:020}-s{session:06}-b{build}-r{retry:03}");
   let path=dir.join(format!("{stem}.txt"));
   match OpenOptions::new().write(true).create_new(true).open(&path){
    Ok(mut file)=>{writeln!(file,"{header} | archive={stem}")?;file.flush()?;if let Err(e)=prune(dir,kind,&stem,epoch){eprintln!("diagnostic retention: {e}");}return Ok(Self{session,stem,path,file,header:header.to_owned(),bytes:header.len() as u64+64,limited:false,totals:Totals::default()});}
    Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(e)
   }
  }
  Err(io::Error::new(io::ErrorKind::AlreadyExists,"archive collisions"))
 }
 pub fn stem(&self)->&str{&self.stem}
 pub fn record(&mut self,stage:&str,result:&str,line:&str)->io::Result<()>{
  self.totals.observe(stage,result);
  if noisy_stage(stage){return Ok(());}
  if self.bytes>=MAX_BYTES{
   if !self.limited{writeln!(self.file,"archive_limit: detailed records capped at 8MiB; summary and benchmarks continue")?;self.limited=true;}
   return Ok(());
  }
  writeln!(self.file,"{line}")?;self.bytes+=line.len() as u64+1;Ok(())
 }
 pub fn benchmark(&mut self,lines:&[(String,String)])->io::Result<()>{
  // Each completed report is a single writer message and a complete block.
  let mut p=self.path.clone();p.set_file_name(format!("{}.benchmark.txt",self.stem));
  let mut out=if self.totals.benchmarks==0{OpenOptions::new().write(true).create_new(true).open(p)?}else{OpenOptions::new().append(true).open(p)?};
  if self.totals.benchmarks==0{writeln!(out,"{} | archive={}",self.header,self.stem)?;}
  writeln!(out,"benchmark={} cadence_windows_30={} cadence_windows_60={}",self.totals.benchmarks+1,self.totals.windows30,self.totals.windows60)?;
  for (stage,result) in lines{writeln!(out,"{stage}: {result}")?;}
  out.flush()?;out.sync_all()?;self.totals.benchmarks+=1;Ok(())
 }
 pub fn flush(&mut self)->io::Result<()>{self.file.flush()}
 pub fn finish(&mut self,reason:&str,dropped:u64)->io::Result<()>{
  writeln!(self.file,"{} detailed_limit={} dropped_global={dropped}",self.totals.summary(),self.limited)?;
  writeln!(self.file,"archive_end: {reason}")?;self.file.flush()?;self.file.sync_all()
 }
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn age_retention_and_orphans(){
  let dir=std::env::temp_dir().join(format!("gv-retention-age-{}",std::process::id()));fs::create_dir(&dir).unwrap();
  let now=1_800_000_000_000u128;
  let stem=|epoch:u128,n:u64|format!("session-{epoch:020}-s{n:06}-b461-r000");
  let old=stem(now-RETENTION_MS,1);let fresh=stem(now-1000,2);let active=stem(now-RETENTION_MS-1,3);let orphan=stem(now-RETENTION_MS,4);
  for s in [&old,&fresh,&active]{for ext in [".txt",".benchmark.txt"]{fs::write(dir.join(format!("{s}{ext}")),"test").unwrap();}}
  fs::write(dir.join(format!("{orphan}.benchmark.txt")),"orphan").unwrap();
  fs::write(dir.join("b461-offline-lab.csv"),"preserve").unwrap();
  fs::write(dir.join("settings.json"),"preserve").unwrap();
  let future=stem(now+1000,5);fs::write(dir.join(format!("{future}.txt")),"future").unwrap();
  prune(&dir,"session",&active,now).unwrap();
  for s in [&old,&orphan]{assert!(!dir.join(format!("{s}.benchmark.txt")).exists());}
  assert!(!dir.join(format!("{old}.txt")).exists());
  for s in [&fresh,&active,&future]{assert!(dir.join(format!("{s}.txt")).exists());}
  assert!(dir.join("settings.json").exists());assert!(dir.join("b461-offline-lab.csv").exists());
  assert!(!expired(&old,0));assert!(!expired(&future,now));
  assert_eq!(RETENTION_MS,172_800_000);
   assert!(noisy_stage("decoder_pacing"));assert!(!noisy_stage("stream_metrics"));assert!(!noisy_stage("decoder_cadence"));
   for stage in ["b459_present_gap","b476_flow","b476_rate","b438_internal_window","b477_rtc","decoder_au_normalization"]{assert!(!noisy_stage(stage));}
  fs::remove_dir_all(dir).unwrap();
 }
 #[test]fn sessions_benchmarks_and_retention(){
  let dir=std::env::temp_dir().join(format!("gv-archive-{}",std::process::id()));fs::create_dir(&dir).unwrap();
  fs::write(dir.join("settings.json"),"keep").unwrap();fs::write(dir.join("connection-status-b382.txt"),"old").unwrap();
  for n in 1..=12{
   let mut a=Archive::open(&dir,123,n,"383","redacted").unwrap();
   a.record("decoder_cadence_window","period_us=33333 matched=150","sample").unwrap();
   a.record("decoder_pull","calls=3 pictures=2 empty=1 probes=3 probe_pictures=2","sample").unwrap();
   a.benchmark(&[("benchmark60_pipeline".into(),"avg_us=50000".into())]).unwrap();
   a.finish("NORMAL",0).unwrap();
   if n==12{let v=fs::read_to_string(&a.path).unwrap();assert!(v.contains("cadence=30"));assert!(v.contains("pull_calls=3 pull_pictures=2"));assert!(v.contains("archive_end: NORMAL"));}
  }
  let count=fs::read_dir(&dir).unwrap().filter_map(Result::ok).filter(|x|x.file_name().to_string_lossy().ends_with(".benchmark.txt")).count();assert_eq!(count,12);
  assert!(dir.join("settings.json").exists());assert!(dir.join("connection-status-b382.txt").exists());
  let a=Archive::open(&dir,123,12,"383","redacted").unwrap();assert!(a.stem.ends_with("r001"));
  fs::remove_dir_all(dir).unwrap();
 }
}
