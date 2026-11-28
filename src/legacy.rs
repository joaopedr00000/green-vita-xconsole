//! One VPK, two independently built SELF executables, same LiveArea title.
use std::{fs,io::Write,path::Path,sync::atomic::{AtomicBool,Ordering}};
const DIR:&str="ux0:data/xcloud-rust";
const MODE:&str="ux0:data/xcloud-rust/legacy-mode";
const BOOT:&str="ux0:data/xcloud-rust/legacy-boot-pending";
static REQUEST:AtomicBool=AtomicBool::new(false);
pub(crate) fn is_legacy()->bool{option_env!("GV_STREAM_ENGINE")==Some("legacy")}
pub(crate) fn requested()->bool{REQUEST.load(Ordering::Acquire)}
pub(crate) fn request()->Result<(),String>{
    let target=if is_legacy(){"app0:eboot.bin"}else{"app0:legacy.self"};
    if !Path::new(target).is_file(){return Err("Bundled executable missing; reinstall the complete VPK.".into());}
    REQUEST.store(true,Ordering::Release);Ok(())
}
#[cfg(target_os="vita")]
#[link(name="SceAppMgr_stub",kind="static")]
unsafe extern "C"{fn sceAppMgrLoadExec(path:*const std::ffi::c_char,argv:*const *mut std::ffi::c_char,opt:*const std::ffi::c_void)->i32;}
fn exec(legacy:bool)->Result<(),String>{
    #[cfg(target_os="vita")]{
        let path=if legacy{c"app0:legacy.self"}else{c"app0:eboot.bin"};
        let r=unsafe{sceAppMgrLoadExec(path.as_ptr(),std::ptr::null(),std::ptr::null())};
        Err(format!("sceAppMgrLoadExec returned 0x{:08X}",r as u32))
    }
    #[cfg(not(target_os="vita"))]{let _=legacy;Err("Restart requires PS Vita".into())}
}
fn remove(path:&str)->std::io::Result<()>{match fs::remove_file(path){Ok(())=>Ok(()),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(()),Err(e)=>Err(e)}}
fn marker(path:&str)->std::io::Result<()>{fs::create_dir_all(DIR)?;let mut f=fs::OpenOptions::new().write(true).create_new(true).open(path)?;f.write_all(b"legacy-v1\n")?;f.sync_all()}
fn selected()->bool{fs::read(MODE).is_ok_and(|s|s==b"legacy-v1\n")}
pub(crate) fn boot(){
    if is_legacy(){return;}
    if Path::new(BOOT).exists(){let _=remove(MODE);let _=remove(BOOT);return;}
    if selected(){
        if !Path::new("app0:legacy.self").is_file()||marker(BOOT).is_err(){let _=remove(MODE);let _=remove(BOOT);return;}
        if let Err(e)=exec(true){eprintln!("Legacy restart: {e}");let _=remove(MODE);let _=remove(BOOT);}
    }
}
pub(crate) fn ready(){if is_legacy(){let _=remove(BOOT);}}
pub(crate) fn finish()->Result<(),String>{
    if !requested(){return Ok(());}
    if is_legacy(){
        remove(MODE).map_err(|e|e.to_string())?;remove(BOOT).map_err(|e|e.to_string())?;
        exec(false)
    }else{
        remove(MODE).map_err(|e|e.to_string())?;remove(BOOT).map_err(|e|e.to_string())?;
        if let Err(e)=marker(MODE).and_then(|_|marker(BOOT)){let _=remove(MODE);let _=remove(BOOT);return Err(e.to_string());}
        let r=exec(true);let _=remove(MODE);let _=remove(BOOT);r
    }
}
