//! Bounded update format generated from the exact release VPK.
use anyhow::{Result,ensure,Context};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeSet,fs::{self,File,OpenOptions},io::{Read,Write},path::Path};
pub(crate) const FILES:[&str;2]=["sce_sys/param.sfo","eboot.bin"];
pub(crate) const LIMIT:u64=128*1024*1024;
pub(crate) const HEADER:usize=64*1024;
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry{pub name:String,pub size:u64,pub sha256:String}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest{pub version:String,pub files:Vec<Entry>,pub resources:Vec<Entry>}
pub(crate) fn valid_hash(s:&str)->bool{s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
pub(crate) fn rank(s:&str)->Option<(u32,u32,u32,u32,u32)>{
    let s=s.strip_prefix('v')?;if s.len()>40{return None;}
    let(core,suffix)=s.split_once('-').unwrap_or((s,""));let mut n=core.split('.');
    fn num(s:&str)->Option<u32>{let n=s.parse::<u32>().ok()?;if n.to_string()!=s{return None;}Some(n)}
    let(a,b,c)=(num(n.next()?)?,num(n.next()?)?,num(n.next()?)?);if n.next().is_some(){return None;}
    let(stable,beta)=if suffix.is_empty(){(1,0)}else{(0,num(suffix.strip_prefix("beta.")?)?)};
    if stable==0&&beta==0{return None;}Some((a,b,c,stable,beta))
}
pub(crate) fn safe_path(p:&str)->bool{!p.is_empty()&&p.len()<=180&&p.split('/').all(|s|!s.is_empty()&&s!="."&&s!=".."&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b"._-".contains(&b)))}
pub(crate) fn hex(b:&[u8])->String{b.iter().map(|b|format!("{b:02x}")).collect()}
pub(crate) fn hash_file(p:&Path)->Result<(u64,String)>{
    let m=fs::metadata(p)?;ensure!(m.is_file()&&m.len()>0&&m.len()<=LIMIT,"invalid file");
    let mut f=File::open(p)?;let mut h=ring::digest::Context::new(&ring::digest::SHA256);let mut b=[0;32768];let mut n=0u64;
    loop{let k=f.read(&mut b)?;if k==0{break;}n+=k as u64;ensure!(n<=m.len(),"file grew");h.update(&b[..k]);}
    ensure!(n==m.len(),"file changed");Ok((n,hex(h.finish().as_ref())))
}
pub(crate) fn matches(p:&Path,e:&Entry)->bool{hash_file(p).is_ok_and(|(n,h)|n==e.size&&h==e.sha256)}
pub(crate) fn entry(p:&Path,name:&str)->Result<Entry>{let(size,sha256)=hash_file(p)?;Ok(Entry{name:name.into(),size,sha256})}
pub(crate) fn small(p:&Path,max:usize)->Result<Vec<u8>>{let mut b=Vec::new();File::open(p)?.take((max+1)as u64).read_to_end(&mut b)?;ensure!(b.len()<=max,"oversize file");Ok(b)}
fn u32le(b:&[u8],i:usize)->Option<usize>{Some(u32::from_le_bytes(b.get(i..i+4)?.try_into().ok()?)as usize)}
fn sfo_value(b:&[u8],key:&str)->Option<String>{
    if b.get(..4)!=Some(b"\0PSF"){return None;}let keys=u32le(b,8)?;let vals=u32le(b,12)?;let n=u32le(b,16)?;
    if n>128||20+n*16>keys||keys>=vals||vals>b.len(){return None;}let mut out=None;
    for i in 0..n{let p=20+i*16;let ko=u16::from_le_bytes(b.get(p..p+2)?.try_into().ok()?)as usize;let len=u32le(b,p+4)?;let max=u32le(b,p+8)?;let off=u32le(b,p+12)?;
        if ko>=vals-keys||len>max||off>b.len()-vals||max>b.len()-vals-off{return None;}
        let k=b.get(keys+ko..vals)?;if k.get(..k.iter().position(|&x|x==0)?)?!=key.as_bytes(){continue;}
        if out.is_some(){return None;}let v=b.get(vals+off..vals+off+len)?;out=Some(std::str::from_utf8(v.get(..v.iter().position(|&x|x==0)?)?).ok()?.to_owned());
    }out
}
pub(crate) fn title(p:&Path)->Result<String>{let b=small(p,8192)?;ensure!(sfo_value(&b,"TITLE_ID").as_deref()==Some("GREENVITA"),"wrong TITLE_ID");let v=sfo_value(&b,"APP_VER").context("missing APP_VER")?;ensure!(v.len()==5&&v.as_bytes()[2]==b'.'&&v.bytes().enumerate().all(|(i,b)|i==2||b.is_ascii_digit()),"invalid APP_VER");Ok(v)}
pub(crate) fn validate(m:&Manifest,tag:&str)->Result<()>{
    ensure!(m.version==tag&&rank(tag).is_some(),"version mismatch");ensure!(m.files.len()==FILES.len()&&m.resources.len()<=256,"invalid manifest count");
    let mut total=0u64;let mut seen=BTreeSet::new();
    for(i,e)in m.files.iter().enumerate(){ensure!(e.name==FILES[i],"invalid executable order");}
    for e in m.files.iter().chain(&m.resources){ensure!(safe_path(&e.name)&&seen.insert(e.name.to_ascii_lowercase())&&valid_hash(&e.sha256)&&e.size>0&&e.size<=LIMIT,"invalid manifest entry");total=total.checked_add(e.size).context("overflow")?;ensure!(total<=LIMIT,"package limit");}
    ensure!(m.files[0].size<=8192&&m.files[1..].iter().all(|e|e.size>100000),"invalid executable sizes");
    ensure!(!m.resources.iter().any(|e|e.name.eq_ignore_ascii_case("legacy.self")),"legacy executable forbidden");
    ensure!(m.resources.iter().any(|e|e.name=="sce_sys/icon0.png")&&m.resources.iter().any(|e|e.name=="sce_sys/livearea/contents/template.xml"),"missing resources");Ok(())
}
pub(crate) fn manifest(f:&mut File,tag:&str)->Result<Manifest>{
    let mut magic=[0;8];f.read_exact(&mut magic)?;ensure!(&magic==b"GVUPD02\0","wrong format");let mut len=[0;4];f.read_exact(&mut len)?;let len=u32::from_le_bytes(len)as usize;ensure!((1..=HEADER).contains(&len),"invalid header");let mut raw=vec![0;len];f.read_exact(&mut raw)?;
    let m:Manifest=serde_json::from_slice(&raw)?;validate(&m,tag)?;let expected=12+len as u64+m.files.iter().map(|e|e.size).sum::<u64>();ensure!(expected==f.metadata()?.len()&&expected<=LIMIT,"invalid package length");Ok(m)
}
pub(crate) fn write_part(src:&mut impl Read,dst:&Path,e:&Entry)->Result<()>{
    let mut out=OpenOptions::new().create_new(true).write(true).open(dst)?;
    let r=(||->Result<()>{let n=std::io::copy(&mut src.take(e.size),&mut out)?;ensure!(n==e.size,"truncated file");out.flush()?;out.sync_all()?;ensure!(matches(dst,e),"file hash mismatch");Ok(())})();drop(out);if r.is_err(){let _=fs::remove_file(dst);}r
}
pub(crate) fn copy_part(src:&Path,dst:&Path,e:&Entry)->Result<()>{ensure!(matches(src,e),"source mismatch");write_part(&mut File::open(src)?,dst,e)}
pub(crate) fn checksum(raw:&[u8],name:&str)->Result<String>{
    let s=std::str::from_utf8(raw)?;let mut lines=s.lines();let mut fields=lines.next().context("missing checksum")?.split_whitespace();let h=fields.next().context("missing hash")?.to_ascii_lowercase();
    ensure!(valid_hash(&h)&&fields.next().is_some_and(|s|s.trim_start_matches('*')==name)&&fields.next().is_none()&&lines.all(|s|s.trim().is_empty()),"invalid checksum");Ok(h)
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn versions(){assert!(rank("v0.3.7")>rank("v0.3.7-beta.99"));assert!(rank("v0.3.7-beta.12")>rank("v0.3.7-beta.2"));for x in ["v0.3.7-beta.0","v0.3.7/../1","v00.3.7","0.3.7","v0.3.7-rc.1"]{assert!(rank(x).is_none());}}
 #[test]fn paths(){for x in ["../eboot.bin","ux0:app","/x","a//b","a\\b","a/./b"]{assert!(!safe_path(x));}assert!(safe_path("sce_sys/livearea/contents/bg0.png"));}
 #[test]fn sums(){let h="a".repeat(64);assert_eq!(checksum(format!("{h}  green-vita-update.bin\n").as_bytes(),"green-vita-update.bin").unwrap(),h);assert!(checksum(format!("{h} other.bin").as_bytes(),"green-vita-update.bin").is_err());}
 #[test]fn malformed_sfo(){assert!(sfo_value(b"\0PSF","TITLE_ID").is_none());assert!(sfo_value(&[0;32],"TITLE_ID").is_none());}
}
