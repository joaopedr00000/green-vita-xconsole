//! Launch the independently installed, pinned upstream comparison client.
// No changes to the current decoder, account, or settings.
#[cfg(target_os="vita")]
#[link(name="SceAppMgr_stub",kind="static")]
unsafe extern "C"{
    fn sceAppMgrLaunchAppByUri(flags:u32,uri:*const std::ffi::c_char)->i32;
}
pub(crate) fn launch()->Result<(),String>{
    #[cfg(target_os="vita")]{
        if !std::path::Path::new("ux0:app/GVLEGACY1/eboot.bin").is_file(){return Err("Install GreenVita Original 0.1.8 (GVLEGACY1) via VitaShell first.".into());}
        let result=unsafe{sceAppMgrLaunchAppByUri(0xFFFFF,c"psgm:play?titleid=GVLEGACY1".as_ptr())};
        if result<0{return Err(format!("Original client launch failed: 0x{:08X}",result as u32));}Ok(())
    }
    #[cfg(not(target_os="vita"))]Err("Original client launch requires PS Vita.".into())
}
