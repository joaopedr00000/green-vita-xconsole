//! Official GitHub update channel; no arbitrary URLs or downgrade.
use anyhow::{Context,Result,ensure};
use std::{io::Write,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::Duration};
use crate::{update_install as install,update_package as pkg};
const CURRENT:&str=concat!("v",env!("CARGO_PKG_VERSION"));
const API:&str="https://api.github.com/repos/joaopedr00000/green-vita-xconsole/releases?per_page=30";
const BASE:&str="https://github.com/joaopedr00000/green-vita-xconsole/releases/download";
const ASSET:&str="green-vita-update-v2.bin";
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Phase{Idle,Checking,Current,Available,Downloading,Preparing,Ready,Cancelled,Error,Manual}
#[derive(Clone,Debug)]
pub(crate) struct Report{pub phase:Phase,pub tag:String,pub notes:String,pub progress:u8,pub detail:String,pub size:u64}
impl Default for Report{fn default()->Self{Self{phase:Phase::Idle,tag:String::new(),notes:String::new(),progress:0,detail:String::new(),size:0}}}
#[derive(Clone)]
pub(crate) struct Updater{state:Arc<Mutex<Report>>,cancel:Arc<AtomicBool>,check_task:Arc<Mutex<Option<tokio::task::AbortHandle>>>}
fn client()->Result<reqwest::Client>{Ok(reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(300))
 .redirect(reqwest::redirect::Policy::custom(|a|{let u=a.url();if a.previous().len()>=5||u.scheme()!="https"||!u.username().is_empty()||u.password().is_some()||u.port_or_known_default()!=Some(443)||!matches!(u.host_str(),Some("github.com"|"api.github.com"|"release-assets.githubusercontent.com"|"objects.githubusercontent.com")){a.error("update redirect rejected")}else{a.follow()}})).user_agent("GreenVita-Updater/2").build()?)}
async fn small(c:&reqwest::Client,url:&str,max:usize)->Result<Vec<u8>>{
 let mut r=c.get(url).send().await?.error_for_status()?;let mut out=Vec::new();while let Some(chunk)=r.chunk().await?{ensure!(chunk.len()<=max-out.len(),"oversize response");out.extend_from_slice(&chunk);}Ok(out)
}
fn candidate(data:&serde_json::Value,beta:bool)->Option<Report>{
 let cur=pkg::rank(CURRENT)?;let mut best=None;
 for r in data.as_array()?{
  let Some(tag)=r.get("tag_name").and_then(|t|t.as_str())else{continue;};let Some(rank)=pkg::rank(tag)else{continue;};let pre=rank.3==0;
  if rank<=cur||r.get("draft").and_then(|v|v.as_bool())!=Some(false)||r.get("prerelease").and_then(|v|v.as_bool())!=Some(pre)||pre&&!beta{continue;}
  let Some(assets)=r.get("assets").and_then(|v|v.as_array())else{continue;};
  let uploaded=|name:&str|assets.iter().filter(|a|a.get("name").and_then(|v|v.as_str())==Some(name)&&a.get("state").and_then(|v|v.as_str())==Some("uploaded")).collect::<Vec<_>>();
  if uploaded("green-vita.vpk").len()!=1||uploaded("green-vita.vpk.sha256").len()!=1{continue;}
  let packages=uploaded(ASSET);let sums=uploaded("green-vita-update-v2.bin.sha256");
  let size=if packages.len()==1&&sums.len()==1{packages[0].get("size").and_then(|v|v.as_u64()).filter(|n|*n>0&&*n<=pkg::LIMIT).unwrap_or(0)}else{0};
  if best.as_ref().is_some_and(|(old,_)|*old>=rank){continue;}
  let notes=r.get("body").and_then(|v|v.as_str()).unwrap_or("").chars().take(1200).collect::<String>();
  best=Some((rank,Report{phase:if size>0{Phase::Available}else{Phase::Manual},tag:tag.into(),notes,progress:0,detail:if size>0{String::new()}else{"This release requires manual VPK installation.".into()},size}));
 }best.map(|(_,r)|r)
}
impl Updater{
 pub(crate) fn new()->Self{let mut r=Report::default();if install::blocked(){r.phase=Phase::Error;r.detail="Previous update requires attention. Reinstall official VPK with VitaShell if necessary.".into();}Self{state:Arc::new(Mutex::new(r)),cancel:Arc::new(AtomicBool::new(false)),check_task:Arc::new(Mutex::new(None))}}
 pub(crate) fn report(&self)->Report{self.state.lock().map(|r|r.clone()).unwrap_or_default()}
 fn set(&self,r:Report){if let Ok(mut s)=self.state.lock(){*s=r;}}
 fn change(&self,phase:Phase,detail:&str){if let Ok(mut s)=self.state.lock(){s.phase=phase;s.detail=detail.into();}}
 pub(crate) fn busy(&self)->bool{matches!(self.report().phase,Phase::Downloading|Phase::Preparing|Phase::Ready)}
 pub(crate) fn checking(&self)->bool{self.report().phase==Phase::Checking}
 pub(crate) fn notice(&self,detail:&str){if let Ok(mut s)=self.state.lock(){s.detail=detail.into();}}
 pub(crate) fn check(&self,beta:bool){
  if option_env!("GREEN_VITA_BUILD")==Some("455"){self.change(Phase::Current,"B455 SamsungTV class tester build: updates disabled. Install official VPK manually.");return;}
  if self.busy(){self.notice("An installation is already in progress.");return;}
  // Settings and metadata lookup remain usable even when the local installer
  // has blocked a previous transaction. Only download/install checks blocked().
  // On the single-thread UI runtime, abort the old lookup before spawning the
  // new one. A stale stable lookup cannot replace a new beta result.
  if let Ok(mut task)=self.check_task.lock(){if let Some(old)=task.take(){old.abort();}}
  self.set(Report{phase:Phase::Checking,detail:if beta{"Checking beta and stable releases..."}else{"Checking stable releases..."}.into(),..Report::default()});
  crate::diagnostics::step("updater_check",if beta{"BETA_BEGIN"}else{"STABLE_BEGIN"});
  let u=self.clone();
  let task=tokio::spawn(async move{
   let result=tokio::time::timeout(Duration::from_secs(20),async{
    let c=client()?;let raw=small(&c,API,2*1024*1024).await?;
    let data:serde_json::Value=serde_json::from_slice(&raw)?;
    ensure!(data.is_array(),"invalid release list");
    Ok::<_,anyhow::Error>(candidate(&data,beta))
   }).await;
   match result{
    Ok(Ok(Some(r)))=>{crate::diagnostics::step("updater_check",if r.phase==Phase::Available{"AVAILABLE"}else{"MANUAL_REQUIRED"});u.set(r);}
    Ok(Ok(None))=>{crate::diagnostics::step("updater_check","NO_NEWER_RELEASE");u.change(Phase::Current,if beta{"No newer compatible beta or stable release."}else{"No newer stable release. Enable Beta for release candidates."});}
    Ok(Err(e))=>{let reason=crate::diagnostics::error_code(&format!("{e:#}"));crate::diagnostics::step("updater_check",reason);u.change(Phase::Error,&format!("GitHub release check failed ({reason}). Retry Check for updates."));}
    Err(_)=>{crate::diagnostics::step("updater_check","TIMEOUT");u.change(Phase::Error,"GitHub release check timed out (20s). Try again.");}
   }
  });
  if let Ok(mut pending)=self.check_task.lock(){*pending=Some(task.abort_handle());}
 }
 pub(crate) fn download(&self){
  if option_env!("GREEN_VITA_BUILD")==Some("455"){self.notice("B455 SamsungTV class tester build: manual installation only.");return;}
  let r=self.report();
  if install::blocked(){self.notice("Direct installation blocked by a previous transaction. Use the official VPK.");return;}
  if r.phase!=Phase::Available{self.notice(match r.phase{Phase::Checking=>"Checking releases. Download is available after the check.",Phase::Manual=>"This release requires manual VPK installation.",Phase::Current=>"No newer release on the selected channel.",_=>"Check for updates before downloading."});return;}
  self.cancel.store(false,Ordering::Release);self.change(Phase::Downloading,"Downloading verified official update package.");crate::diagnostics::step("updater_install","DOWNLOAD_BEGIN");let u=self.clone();
  tokio::spawn(async move{
   let result=async{
    let c=client()?;let url=format!("{BASE}/{}",r.tag);let raw=small(&c,&format!("{url}/{ASSET}.sha256"),4096).await?;let expected=pkg::checksum(&raw,ASSET)?;
    ensure!(!u.cancelled(),"cancelled");let path=install::begin()?;let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    let mut response=c.get(format!("{url}/{ASSET}")).send().await?.error_for_status()?;if let Some(n)=response.content_length(){ensure!(n==r.size,"download size mismatch");}
    let mut count=0u64;let mut hash=ring::digest::Context::new(&ring::digest::SHA256);
    while let Some(chunk)=response.chunk().await?{ensure!(!u.cancelled(),"cancelled");count=count.checked_add(chunk.len()as u64).context("size overflow")?;ensure!(count<=r.size,"download exceeds advertised size");file.write_all(&chunk)?;hash.update(&chunk);if let Ok(mut s)=u.state.lock(){s.progress=(count*100/r.size)as u8;}tokio::task::yield_now().await;}
    file.sync_all()?;drop(file);ensure!(count==r.size&&pkg::hex(hash.finish().as_ref())==expected,"download checksum mismatch");
    u.change(Phase::Preparing,"Verifying resources and backing up installed files");
    let tag=r.tag.clone();let flag=u.cancel.clone();tokio::task::spawn_blocking(move||install::prepare(&tag,&flag)).await??;
    if u.cancelled(){install::cancel_ready()?;anyhow::bail!("cancelled");}Ok::<_,anyhow::Error>(())
   }.await;
   match result{Ok(())=>{crate::diagnostics::step("updater_install","PACKAGE_VERIFIED_READY");u.change(Phase::Ready,"Verified. Restarting to install.");},Err(e)=>{crate::diagnostics::step("updater_install",crate::diagnostics::error_code(&format!("{e:#}")));install::abort_stage();if u.cancelled(){u.change(Phase::Cancelled,"Update cancelled.");}else if e.to_string().contains("manual VPK required"){u.change(Phase::Manual,"Resources differ. Install full official VPK with VitaShell.");}else{u.change(Phase::Error,&format!("Update failed: {}",e.to_string().chars().take(180).collect::<String>()));}}}
  });
 }
 pub(crate) fn cancel(&self){if self.busy(){self.cancel.store(true,Ordering::Release);self.notice("Cancelling update safely...");crate::diagnostics::step("updater_install","CANCEL_REQUESTED");}}
 pub(crate) fn cancelled(&self)->bool{self.cancel.load(Ordering::Acquire)}
 pub(crate) fn cancel_ready(&self){match install::cancel_ready(){Ok(())=>self.change(Phase::Cancelled,"Update cancelled."),Err(_)=>self.change(Phase::Error,"Could not cancel staged update; reopen app to recover.")}}
}
