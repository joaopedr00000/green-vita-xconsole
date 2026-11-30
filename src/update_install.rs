//! Only our own title is writable; no promotion of unrelated applications.
use anyhow::{Context,Result,ensure,bail};
use serde::{Serialize,Deserialize};
use std::{fs::{self,File,OpenOptions},io::Write,path::{Path,PathBuf},sync::atomic::{AtomicBool,Ordering}};
use crate::update_package::{self as pkg,Entry,FILES};
const ROOT:&str="ux0:data/green-vita/DirectUpdateV2";
const LIVE:&str="ux0:app/GREENVITA";
const CURRENT:&str=concat!("v",env!("CARGO_PKG_VERSION"));
static REQUEST:AtomicBool=AtomicBool::new(false);
static BLOCKED:AtomicBool=AtomicBool::new(false);
static CONFIRM:AtomicBool=AtomicBool::new(false);
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal{version:String,old:Vec<Entry>,new:Vec<Entry>}
fn root()->PathBuf{PathBuf::from(ROOT)}
fn live(i:usize)->PathBuf{Path::new(LIVE).join(FILES[i])}
fn slot(prefix:&str,i:usize)->PathBuf{root().join(format!("{prefix}{i}"))}
fn journal()->PathBuf{root().join("pending.json")}
pub(crate) fn requested()->bool{REQUEST.load(Ordering::Acquire)}
pub(crate) fn blocked()->bool{BLOCKED.load(Ordering::Acquire)}
pub(crate) fn request(){REQUEST.store(true,Ordering::Release);}
#[cfg(target_os="vita")]
#[link(name="SceAppMgr_stub",kind="static")]
unsafe extern "C"{
 fn sceAppMgrUmount(path:*const std::ffi::c_char)->i32;
 fn sceAppMgrLoadExec(path:*const std::ffi::c_char,argv:*const *mut std::ffi::c_char,opt:*const std::ffi::c_void)->i32;
}
#[cfg(target_os="vita")]
#[link(name="SceIofilemgr_stub",kind="static")]
unsafe extern "C"{
 fn sceIoSync(path:*const std::ffi::c_char,flags:u32)->i32;
 fn sceIoRename(from:*const std::ffi::c_char,to:*const std::ffi::c_char)->i32;
}
fn sync_disk()->Result<()>{#[cfg(target_os="vita")]{let r=unsafe{sceIoSync(c"ux0:".as_ptr(),0)};ensure!(r>=0,"sync failed {r:#x}");}Ok(())}
fn rename(a:&Path,b:&Path)->Result<()>{
 #[cfg(target_os="vita")]{let a=std::ffi::CString::new(a.to_str().context("bad path")?)?;let b=std::ffi::CString::new(b.to_str().context("bad path")?)?;let r=unsafe{sceIoRename(a.as_ptr(),b.as_ptr())};ensure!(r>=0,"rename failed {r:#x}");Ok(())}
 #[cfg(not(target_os="vita"))]{fs::rename(a,b)?;Ok(())}
}
fn unmount()->Result<()>{#[cfg(target_os="vita")]{let r=unsafe{sceAppMgrUmount(c"app0:".as_ptr())};ensure!(r>=0,"unmount failed {r:#x}");Ok(())}#[cfg(not(target_os="vita"))]{bail!("Vita required")}}
fn restart()->Result<()>{#[cfg(target_os="vita")]{let r=unsafe{sceAppMgrLoadExec(c"app0:eboot.bin".as_ptr(),std::ptr::null(),std::ptr::null())};bail!("restart returned {r:#x}")}#[cfg(not(target_os="vita"))]{bail!("Vita required")}}
fn missing(p:&Path)->bool{fs::metadata(p).is_err_and(|e|e.kind()==std::io::ErrorKind::NotFound)}
fn write_new(p:&Path,b:&[u8])->Result<()>{let mut f=OpenOptions::new().write(true).create_new(true).open(p)?;f.write_all(b)?;f.sync_all()?;Ok(())}
fn read()->Result<Journal>{let j:Journal=serde_json::from_slice(&pkg::small(&journal(),pkg::HEADER)?)?;ensure!(pkg::rank(&j.version).is_some()&&j.old.len()==FILES.len()&&j.new.len()==FILES.len(),"invalid journal");for(i,name)in FILES.iter().enumerate(){for e in [&j.old[i],&j.new[i]]{ensure!(e.name==*name&&e.size>0&&e.size<=pkg::LIMIT&&pkg::valid_hash(&e.sha256),"invalid journal entry");}}Ok(j)}
fn all(es:&[Entry])->bool{es.iter().enumerate().all(|(i,e)|pkg::matches(&live(i),e))}
fn backup(j:&Journal)->bool{j.old.iter().enumerate().all(|(i,e)|pkg::matches(&slot("old",i),e))&&pkg::title(&slot("old",0)).is_ok()}
fn known(j:&Journal)->bool{(0..FILES.len()).all(|i|missing(&live(i))||pkg::matches(&live(i),&j.old[i])||pkg::matches(&live(i),&j.new[i]))}
fn owned()->bool{pkg::small(&root().join("owner"),64).is_ok_and(|b|b==b"GREENVITA-DIRECT-V2\n")}
fn clean()->Result<()>{
 ensure!(owned(),"unowned staging directory");let mut names=vec!["package.bin".to_owned(),"pending.json".to_owned(),"pending.tmp".to_owned(),"owner".to_owned()];
 for p in ["old","new","park","restore","discard"]{for i in 0..FILES.len(){names.push(format!("{p}{i}"));}}
 for e in fs::read_dir(root())?{let e=e?;ensure!(names.contains(&e.file_name().to_string_lossy().into_owned())&&e.file_type()?.is_file(),"unknown staging content");}
 if journal().is_file(){fs::remove_file(journal())?;sync_disk()?;}
 for n in names{if n=="owner"{continue;}let p=root().join(n);if !missing(&p){fs::remove_file(p)?;}}
 fs::remove_file(root().join("owner"))?;fs::remove_dir(root())?;sync_disk()
}
pub(crate) fn begin()->Result<PathBuf>{ensure!(!blocked(),"previous update requires attention");fs::create_dir_all("ux0:data/green-vita")?;fs::create_dir(root()).context("existing staging directory")?;write_new(&root().join("owner"),b"GREENVITA-DIRECT-V2\n")?;Ok(root().join("package.bin"))}
pub(crate) fn abort_stage(){if owned()&&missing(&journal()){let _=clean();}}
pub(crate) fn prepare(tag:&str,flag:&AtomicBool)->Result<()>{
 ensure!(owned()&&missing(&journal())&&pkg::rank(tag)>pkg::rank(CURRENT),"unsafe update");
 let mut f=File::open(root().join("package.bin"))?;let m=pkg::manifest(&mut f,tag)?;let old_ver=pkg::title(&live(0))?;
 for r in &m.resources{ensure!(!flag.load(Ordering::Acquire),"cancelled");ensure!(pkg::matches(&Path::new(LIVE).join(&r.name),r),"manual VPK required: resources differ");}
 let mut old=Vec::new();
 for(i,e)in m.files.iter().enumerate(){ensure!(!flag.load(Ordering::Acquire),"cancelled");pkg::write_part(&mut f,&slot("new",i),e)?;let original=pkg::entry(&live(i),FILES[i])?;pkg::copy_part(&live(i),&slot("old",i),&original)?;old.push(original);}
 ensure!(pkg::title(&slot("new",0))?>=old_ver,"APP_VER downgrade");ensure!(!flag.load(Ordering::Acquire),"cancelled");
 let j=Journal{version:tag.into(),old,new:m.files};ensure!(all(&j.old)&&backup(&j),"installed package changed");
 write_new(&root().join("pending.tmp"),&serde_json::to_vec(&j)?)?;rename(&root().join("pending.tmp"),&journal())?;sync_disk()
}
pub(crate) fn cancel_ready()->Result<()>{let j=read()?;ensure!(all(&j.old)&&backup(&j),"cannot cancel active transaction");clean()}
fn swap(from:&Path,to:&Path,park:&Path,incoming:&Entry,outgoing:&Entry)->Result<()>{
 ensure!(pkg::matches(from,incoming)&&pkg::matches(to,outgoing),"swap identity mismatch");
 if rename(from,to).is_ok(){ensure!(pkg::matches(to,incoming),"replacement verification failed");return Ok(());}
 ensure!(pkg::matches(from,incoming)&&pkg::matches(to,outgoing)&&missing(park),"unsafe replacement");rename(to,park)?;
 if rename(from,to).is_err(){if missing(to)&&pkg::matches(park,outgoing){let _=rename(park,to);}bail!("replacement failed");}ensure!(pkg::matches(to,incoming),"replacement verification failed");Ok(())
}
fn restore(j:&Journal)->Result<()>{
 ensure!(backup(j)&&known(j),"unknown installed file; refusing overwrite");
 for i in (0..FILES.len()).rev(){if pkg::matches(&live(i),&j.old[i]){continue;}let t=slot("restore",i);if missing(&t){pkg::copy_part(&slot("old",i),&t,&j.old[i])?;}ensure!(pkg::matches(&t,&j.old[i]),"restore verification failed");
 if missing(&live(i)){rename(&t,&live(i))?;}else{swap(&t,&live(i),&slot("discard",i),&j.old[i],&j.new[i])?;}sync_disk()?;}
 ensure!(all(&j.old),"rollback incomplete");Ok(())
}
pub(crate) fn finish()->Result<()>{
 ensure!(requested()&&owned(),"invalid request");let j=read()?;ensure!(pkg::rank(&j.version)>pkg::rank(CURRENT)&&all(&j.old)&&backup(&j),"transaction changed");
 ensure!(j.new.iter().enumerate().all(|(i,e)|pkg::matches(&slot("new",i),e))&&pkg::title(&slot("new",0)).is_ok(),"new files changed");unmount()?;
 let r=(||->Result<()>{for i in 0..FILES.len(){swap(&slot("new",i),&live(i),&slot("park",i),&j.new[i],&j.old[i])?;sync_disk()?;}ensure!(all(&j.new),"post-install verification failed");restart()})();
 eprintln!("update commit/restart failed: {r:?}");restore(&j).context("rollback failed; reinstall official VPK with VitaShell")?;let _=restart();bail!("update rolled back; reopen GreenVita")
}
pub(crate) fn startup()->Result<()>{
 if missing(&root()){return Ok(());}if !owned(){BLOCKED.store(true,Ordering::Release);return Ok(());}
 if missing(&journal()){if clean().is_err(){BLOCKED.store(true,Ordering::Release);}return Ok(());}
 let mut unmounted=false;
 let r=(||->Result<()>{let j=read()?;
 if all(&j.new)&&j.version==CURRENT&&backup(&j){CONFIRM.store(true,Ordering::Release);return Ok(());}
 if all(&j.old)&&backup(&j){clean()?;BLOCKED.store(true,Ordering::Release);return Ok(());}
 ensure!(backup(&j)&&known(&j),"unknown installed package");unmount()?;unmounted=true;restore(&j)?;restart()})();
 if r.is_err(){BLOCKED.store(true,Ordering::Release);eprintln!("update recovery requires attention: {r:?}");}
 if unmounted{return r.context("reopen GreenVita or reinstall official VPK with VitaShell");}Ok(())
}
pub(crate) fn confirm_display(){if !CONFIRM.swap(false,Ordering::AcqRel){return;}let r=(||->Result<()>{let j=read()?;ensure!(j.version==CURRENT&&all(&j.new)&&backup(&j),"boot verification failed");clean()})();if r.is_err(){BLOCKED.store(true,Ordering::Release);}}

#[cfg(test)]mod tests{
 use super::*;use crate::update_package::Manifest;
 fn sfo()->Vec<u8>{
  let mut b=Vec::new();b.extend(b"\0PSF");b.extend(0x101u32.to_le_bytes());b.extend(52u32.to_le_bytes());b.extend(72u32.to_le_bytes());b.extend(2u32.to_le_bytes());
  for (ko,len,max,off) in [(0u16,10u32,12u32,0u32),(9,6,8,12)]{b.extend(ko.to_le_bytes());b.extend(0x204u16.to_le_bytes());b.extend(len.to_le_bytes());b.extend(max.to_le_bytes());b.extend(off.to_le_bytes());}
  b.extend(b"TITLE_ID\0APP_VER\0");b.resize(72,0);b.extend(b"GREENVITA\0");b.resize(84,0);b.extend(b"00.00\0");b.resize(92,0);b
 }
 fn make_stage(tag:&str)->Journal{
  let p=begin().unwrap();
  let new=[sfo(),vec![8u8;100002]];
  let files:Vec<Entry>=new.iter().zip(FILES).map(|(b,n)|Entry{name:n.into(),size:b.len()as u64,sha256:pkg::hex(ring::digest::digest(&ring::digest::SHA256,b).as_ref())}).collect();
  let resources=["sce_sys/icon0.png","sce_sys/livearea/contents/template.xml"].iter().map(|n|pkg::entry(&Path::new(LIVE).join(n),n).unwrap()).collect();
  let m=Manifest{version:tag.into(),files,resources};
  let raw=serde_json::to_vec(&m).unwrap();let mut f=File::create(p).unwrap();f.write_all(b"GVUPD02\0").unwrap();f.write_all(&(raw.len()as u32).to_le_bytes()).unwrap();f.write_all(&raw).unwrap();for b in &new{f.write_all(b).unwrap();}drop(f);
  prepare(tag,&AtomicBool::new(false)).unwrap();read().unwrap()
 }
 #[test]fn transaction_cancel_mixed_rollback_and_confirm(){
  // Single filesystem test in a private temporary working directory; Vita
  // mount names are ordinary relative directories on the Linux host.
  let cwd=std::env::current_dir().unwrap();let dir=std::env::temp_dir().join(format!("gv-update-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&dir).unwrap();
  struct Guard(PathBuf,PathBuf);impl Drop for Guard{fn drop(&mut self){let _=std::env::set_current_dir(&self.0);let _=fs::remove_dir_all(&self.1);}}
  let _g=Guard(cwd,dir.clone());std::env::set_current_dir(&dir).unwrap();
  fs::create_dir_all(Path::new(LIVE).join("sce_sys/livearea/contents")).unwrap();
  fs::write(live(0),sfo()).unwrap();fs::write(live(1),vec![2u8;100002]).unwrap();
  fs::write(Path::new(LIVE).join("sce_sys/icon0.png"),b"icon").unwrap();fs::write(Path::new(LIVE).join("sce_sys/livearea/contents/template.xml"),b"xml").unwrap();
  // Derive a strictly newer release from the tested binary, not a fixed beta.
  let (major,minor,patch,stable,beta)=pkg::rank(CURRENT).expect("valid current version");
  let next=if stable==0 {format!("v{major}.{minor}.{patch}-beta.{}",beta.checked_add(1).unwrap())} else {format!("v{major}.{minor}.{}-beta.1",patch.checked_add(1).unwrap())};
  let tag=next.as_str();
  assert!(pkg::rank(tag)>pkg::rank(CURRENT));
  // The installer must continue to reject reinstalling the current version.
  begin().unwrap();assert!(prepare(CURRENT,&AtomicBool::new(false)).is_err());abort_stage();assert!(missing(&root()));
  let j=make_stage(tag);assert!(all(&j.old)&&backup(&j));cancel_ready().unwrap();assert!(missing(&root())&&all(&j.old));
  let j=make_stage(tag);swap(&slot("new",1),&live(1),&slot("park",1),&j.new[1],&j.old[1]).unwrap();assert!(!all(&j.old)&&known(&j));
  fs::write(live(0),b"unknown").unwrap();assert!(restore(&j).is_err());assert_eq!(fs::read(live(0)).unwrap(),b"unknown");
  fs::remove_file(live(0)).unwrap();restore(&j).unwrap();assert!(all(&j.old));clean().unwrap();
  let j=make_stage(tag);for i in 0..FILES.len(){swap(&slot("new",i),&live(i),&slot("park",i),&j.new[i],&j.old[i]).unwrap();}assert!(all(&j.new)&&backup(&j));clean().unwrap();assert!(missing(&root())&&all(&j.new));
 }
}
