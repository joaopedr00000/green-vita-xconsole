//! Same-volume migration. Never overwrite, copy-then-delete, or follow links.
//! Runs before settings, token store, updater, or diagnostics are opened.
use std::{fs,io,path::{Path,PathBuf}};
pub(crate) const ROOT:&str="ux0:data/green-vita";
const OLD:&str="ux0:data/xcloud-rust";
const OLD_LEGACY:&str="ux0:data/gv-original";

fn meta(p:&Path)->io::Result<Option<fs::Metadata>>{
    match fs::symlink_metadata(p){Ok(m)=>Ok(Some(m)),Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(None),Err(e)=>Err(e)}
}
fn directory(p:&Path)->io::Result<()>{
    match meta(p)?{
        Some(m) if m.is_dir()&&!m.file_type().is_symlink()=>Ok(()),
        Some(_)=>Err(io::Error::new(io::ErrorKind::InvalidData,"storage path is not a directory")),
        None=>fs::create_dir(p),
    }
}
fn validate(p:&Path)->io::Result<()>{
    let m=fs::symlink_metadata(p)?;
    if m.file_type().is_symlink()||(!m.is_dir()&&!m.is_file()){return Err(io::Error::new(io::ErrorKind::InvalidData,"unsupported storage entry"));}
    if m.is_dir(){for e in fs::read_dir(p)?{validate(&e?.path())?;}}
    Ok(())
}
fn checked_move(src:&Path,dst:&Path)->io::Result<()>{
    if meta(dst)?.is_some(){return Err(io::Error::new(io::ErrorKind::AlreadyExists,"migration destination exists"));}
    // Same ux0 mount: rename preserves the bytes and names without temporary copies.
    fs::rename(src,dst)?;
    if meta(src)?.is_some()||meta(dst)?.is_none(){return Err(io::Error::other("migration rename verification failed"));}
    Ok(())
}
struct Conflicts{root:PathBuf,run:Option<PathBuf>}
impl Conflicts{
    fn new(root:&Path)->Self{Self{root:root.to_owned(),run:None}}
    fn preserve(&mut self,src:&Path,relative:&Path)->io::Result<()>{
        if self.run.is_none(){
            directory(&self.root)?;
            for n in 0..10000{
                let p=self.root.join(format!("migration-{n:04}"));
                match fs::create_dir(&p){Ok(())=>{self.run=Some(p);break;},Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(e)}
            }
        }
        let run=self.run.as_ref().ok_or_else(||io::Error::other("migration conflict slots exhausted"))?;
        let dst=run.join(relative);
        if let Some(parent)=dst.parent(){fs::create_dir_all(parent)?;}
        checked_move(src,&dst)
    }
}
fn merge(src:&Path,dst:&Path,relative:&Path,conflicts:&mut Conflicts)->io::Result<()>{
    let Some(sm)=meta(src)?else{return Ok(());};
    if sm.file_type().is_symlink()||(!sm.is_dir()&&!sm.is_file()){return Err(io::Error::new(io::ErrorKind::InvalidData,"unsupported migration source"));}
    match meta(dst)?{
        None=>checked_move(src,dst),
        Some(dm) if sm.is_dir()&&dm.is_dir()&&!dm.file_type().is_symlink()=>{
            for e in fs::read_dir(src)?{
                let e=e?;let name=e.file_name();
                merge(&e.path(),&dst.join(&name),&relative.join(&name),conflicts)?;
            }
            // Only remove an empty directory: never recursively delete source.
            fs::remove_dir(src)
        }
        Some(_)=>conflicts.preserve(src,relative)
    }
}
fn migrate(old:&Path,legacy:&Path,new:&Path)->io::Result<()>{
    // Validate entire source trees before moving anything.
    for src in [old,legacy]{
        if let Some(m)=meta(src)?{if !m.is_dir()||m.file_type().is_symlink(){return Err(io::Error::new(io::ErrorKind::InvalidData,"old storage is not a directory"));}validate(src)?;}
    }
    if meta(new)?.is_none(){
        if meta(old)?.is_some(){checked_move(old,new)?;}else{directory(new)?;}
    }else{directory(new)?;}
    let mut conflicts=Conflicts::new(&new.join("migration-conflicts"));
    // Reserve the conflict folder: if the old tree contains one, move it as
    // a unit into a distinct run rather than merging it with current backups.
    if meta(old)?.is_some(){
        for e in fs::read_dir(old)?{
            let e=e?;let name=e.file_name();let rel=Path::new("modern").join(&name);
            if name=="migration-conflicts"&&meta(&new.join(&name))?.is_some(){conflicts.preserve(&e.path(),&rel)?;}
            else{merge(&e.path(),&new.join(&name),&rel,&mut conflicts)?;}
        }
        fs::remove_dir(old)?;
    }
    merge(legacy,&new.join("legacy"),Path::new("legacy"),&mut conflicts)?;
    if meta(old)?.is_some()||meta(legacy)?.is_some(){return Err(io::Error::other("old storage remains"));}
    Ok(())
}
pub(crate) fn startup()->io::Result<()>{
    migrate(Path::new(OLD),Path::new(OLD_LEGACY),Path::new(ROOT))
}
#[cfg(test)]mod tests{
    use super::*;
    fn temp(label:&str)->PathBuf{
        let p=std::env::temp_dir().join(format!("gv-migration-{}-{label}",std::process::id()));fs::create_dir(&p).unwrap();p
    }
    #[test]fn new_destination_and_restart(){
        let p=temp("new");let old=p.join("old");let legacy=p.join("legacy");let new=p.join("new");
        fs::create_dir(&old).unwrap();fs::write(old.join("tokens"),b"opaque bytes").unwrap();
        fs::create_dir(&legacy).unwrap();fs::write(legacy.join("settings"),b"legacy").unwrap();
        migrate(&old,&legacy,&new).unwrap();assert!(!old.exists()&&!legacy.exists());
        assert_eq!(fs::read(new.join("tokens")).unwrap(),b"opaque bytes");assert_eq!(fs::read(new.join("legacy/settings")).unwrap(),b"legacy");
        migrate(&old,&legacy,&new).unwrap();fs::remove_dir_all(p).unwrap();
    }
    #[test]fn merge_existing_cache_and_conflicts(){
        let p=temp("merge");let old=p.join("old");let legacy=p.join("legacy");let new=p.join("new");
        fs::create_dir_all(old.join("sub")).unwrap();fs::create_dir_all(new.join("sub")).unwrap();fs::create_dir(&legacy).unwrap();fs::create_dir(new.join("legacy")).unwrap();
        fs::write(old.join("settings"),b"old").unwrap();fs::write(new.join("settings"),b"new").unwrap();fs::write(old.join("sub/log"),b"log").unwrap();fs::write(new.join("sub/cache"),b"cache").unwrap();
        fs::write(legacy.join("tokens"),b"old legacy").unwrap();fs::write(new.join("legacy/tokens"),b"new legacy").unwrap();
        migrate(&old,&legacy,&new).unwrap();assert!(!old.exists()&&!legacy.exists());
        assert_eq!(fs::read(new.join("settings")).unwrap(),b"new");assert_eq!(fs::read(new.join("sub/log")).unwrap(),b"log");assert_eq!(fs::read(new.join("sub/cache")).unwrap(),b"cache");
        assert_eq!(fs::read(new.join("migration-conflicts/migration-0000/modern/settings")).unwrap(),b"old");
        assert_eq!(fs::read(new.join("migration-conflicts/migration-0000/legacy/tokens")).unwrap(),b"old legacy");
        fs::remove_dir_all(p).unwrap();
    }
    #[test]fn failure_preserves_source(){
        let p=temp("failure");let old=p.join("old");let legacy=p.join("legacy");let new=p.join("new");
        fs::create_dir(&old).unwrap();fs::write(old.join("account"),b"preserve").unwrap();fs::write(&new,b"not directory").unwrap();
        assert!(migrate(&old,&legacy,&new).is_err());assert_eq!(fs::read(old.join("account")).unwrap(),b"preserve");
        fs::remove_dir_all(p).unwrap();
    }
    #[cfg(unix)]#[test]fn refuses_links_before_moving(){
        let p=temp("link");let old=p.join("old");let legacy=p.join("legacy");let new=p.join("new");
        fs::create_dir(&old).unwrap();fs::write(p.join("outside"),b"keep").unwrap();std::os::unix::fs::symlink(p.join("outside"),old.join("link")).unwrap();
        assert!(migrate(&old,&legacy,&new).is_err());assert!(old.exists());assert_eq!(fs::read(p.join("outside")).unwrap(),b"keep");fs::remove_dir_all(p).unwrap();
    }
}
