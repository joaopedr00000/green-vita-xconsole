//! Durable per-process suite checkpoint. Only the isolated lab directory is touched.
use std::{fs::{self,File,OpenOptions},io::{self,Write,Read},path::{Path,PathBuf}};
const N:usize=1;
fn planned(i:usize)->usize{[21][i]}
fn planned_for(root:&Path,i:usize)->usize{if root.ends_with("quick"){[11][i]}else{planned(i)}}
pub struct Suite{root:PathBuf,dir:PathBuf}
fn new_file(path:&Path,bytes:&[u8])->io::Result<()>{let mut f=OpenOptions::new().create_new(true).write(true).open(path)?;f.write_all(bytes)?;f.sync_all()}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=24&&id.bytes().all(|b|b.is_ascii_digit())}
fn read_small(path:&Path)->io::Result<String>{let mut s=String::new();File::open(path)?.take(8193).read_to_string(&mut s)?;if s.len()>8192{return Err(io::Error::other("checkpoint too large"));}Ok(s)}
impl Suite{
 pub fn create(root:&str)->io::Result<Self>{
  let root=PathBuf::from(root);fs::create_dir_all(&root)?;
  let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis().to_string();
  let dir=root.join(format!("suite-{stamp}"));fs::create_dir(&dir)?;
  new_file(&root.join("active.txt"),stamp.as_bytes())?;Ok(Self{root,dir})
 }
 pub fn open(root:&str)->io::Result<Option<Self>>{
  let root=PathBuf::from(root);let id=match read_small(&root.join("active.txt")){Ok(v)=>v,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e)};
  if !valid_id(&id){return Err(io::Error::other("invalid suite checkpoint; preserve logs"));}
  let dir=root.join(format!("suite-{id}"));if !dir.is_dir(){return Err(io::Error::other("suite folder missing"));}Ok(Some(Self{root,dir}))
 }
 fn done(&self,i:usize)->PathBuf{self.dir.join(format!("api-{i}-done.txt"))}
 fn running(&self,i:usize)->PathBuf{self.dir.join(format!("api-{i}-running.txt"))}
 pub fn next(&self)->io::Result<Option<usize>>{
  for i in 0..N{match read_small(&self.done(i)){Ok(s)=>{
   if !s.ends_with('\n')||!["COMPLETE","FAILED","INTERRUPTED"].iter().any(|x|s.starts_with(&format!("status={x} "))){return Err(io::Error::other("invalid group result; preserve logs"));}
  },Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(Some(i)),Err(e)=>return Err(e)}}
  Ok(None)
 }
 pub fn in_progress(&self,i:usize)->io::Result<bool>{match fs::metadata(self.running(i)){Ok(_)=>Ok(true),Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(false),Err(e)=>Err(e)}}
 pub fn begin(&self,i:usize,stamp:u128)->io::Result<String>{
  if self.next()?!=Some(i){return Err(io::Error::other("group out of order"));}
  let filename=format!("api-{i}-{stamp}.txt");
  new_file(&self.running(i),filename.as_bytes())?;
  Ok(self.dir.join(filename).to_string_lossy().into_owned())
 }
 pub fn pause(&self,i:usize)->io::Result<()>{fs::remove_file(self.running(i))}
 pub fn finish_group(&self,i:usize,status:&str,attempted:usize,completed:usize,strict:usize,reason:&str)->io::Result<()>{
  if self.next()?!=Some(i)||!["COMPLETE","FAILED","INTERRUPTED"].contains(&status)||attempted>planned_for(&self.root,i)||completed>attempted||strict>completed||(status=="COMPLETE"&&completed!=planned_for(&self.root,i)){return Err(io::Error::other("invalid group transition"));}
  let report=read_small(&self.running(i))?;
  new_file(&self.done(i),format!("status={status} api={i} attempted={attempted} completed={completed} strict={strict} report={report} reason={:?}\n",reason.chars().take(512).collect::<String>()).as_bytes())?;
  fs::remove_file(self.running(i))?;Ok(())
 }
 pub fn finalize(&self)->io::Result<String>{
  if self.next()?.is_some(){return Err(io::Error::other("suite not finished"));}
  // Rebuild the consolidated report from saved files, never overwrite source logs.
  let quick=self.root.ends_with("quick");let path=self.dir.join(if quick{"B449-quick-combined.txt"}else{"B449-combined.txt"});
  let mut f=File::create(&path)?;
  writeln!(f,"B449 {} SUITE planned_groups=1 planned_cases={}; COMPLETE, FAILED and INTERRUPTED are distinct.",if quick{"QUICK"}else{"FULL"},planned_for(&self.root,0))?;
  for i in 0..N{f.write_all(read_small(&self.done(i))?.as_bytes())?;}
  let mut reports=Vec::new();
  for entry in fs::read_dir(&self.dir)?{let p=entry?.path();let n=p.file_name().and_then(|x|x.to_str()).unwrap_or("");if n.starts_with("api-")&&n.ends_with(".txt")&&!n.ends_with("-done.txt")&&!n.ends_with("-running.txt"){reports.push(p);}}
  reports.sort();
  for p in reports{writeln!(f,"\n===== {} =====",p.file_name().unwrap().to_string_lossy())?;io::copy(&mut File::open(p)?,&mut f)?;}
  f.sync_all()?;fs::remove_file(self.root.join("active.txt"))?;Ok(path.to_string_lossy().into_owned())
 }
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn lifecycle(){let root=std::env::temp_dir().join(format!("gv-suite-{}",std::process::id()));let _=fs::remove_dir_all(&root);let s=Suite::create(root.to_str().unwrap()).unwrap();assert_eq!(s.next().unwrap(),Some(0));let p=s.begin(0,1).unwrap();fs::write(p,"example").unwrap();let s=Suite::open(root.to_str().unwrap()).unwrap().unwrap();assert!(s.in_progress(0).unwrap());s.pause(0).unwrap();assert!(!s.in_progress(0).unwrap());for i in 0..1{let p=s.begin(i,2).unwrap();fs::write(p,"sample").unwrap();s.finish_group(i,if i==1{"FAILED"}else{"COMPLETE"},planned(i),if i==1{1}else{planned(i)},0,"").unwrap();}assert!(s.next().unwrap().is_none());let p=s.finalize().unwrap();assert!(fs::read_to_string(p).unwrap().contains("status=COMPLETE"));assert!(Suite::open(root.to_str().unwrap()).unwrap().is_none());fs::remove_dir_all(root).unwrap();}
}

#[cfg(test)]mod quick_tests{use super::*;#[test]fn quick_and_full_are_independent(){let root=std::env::temp_dir().join(format!("gv-suite-quick-{}",std::process::id()));let _=fs::remove_dir_all(&root);let full=Suite::create(root.to_str().unwrap()).unwrap();let qp=root.join("quick");let q=Suite::create(qp.to_str().unwrap()).unwrap();assert_eq!(planned_for(&full.root,0),21);assert_eq!(planned_for(&q.root,0),11);let path=q.begin(0,1).unwrap();fs::write(path,"quick").unwrap();assert!(q.finish_group(0,"COMPLETE",10,10,10,"").is_err());q.finish_group(0,"COMPLETE",11,11,11,"").unwrap();let result=q.finalize().unwrap();assert!(result.ends_with("B449-quick-combined.txt"));assert!(fs::read_to_string(result).unwrap().contains("planned_cases=11"));assert!(Suite::open(root.to_str().unwrap()).unwrap().is_some());assert!(Suite::open(qp.to_str().unwrap()).unwrap().is_none());fs::remove_dir_all(root).unwrap();}}
