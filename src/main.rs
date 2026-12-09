use vita_newlib_shims as _;

mod api;
mod api_xbox;
mod app;
mod diagnostics;
mod storage_migration;
mod i18n;
mod input;
mod native_input;
mod experimental;
mod jobs;
mod safe_memory;
mod settings;
mod shell;
mod streaming;
mod updates;
mod update_package;
mod update_install;
mod favorites;

use api_xbox::api::{
    ApiClient, ApiClientConfig, Console, ConsolesResponse, StreamKind, WaitTimeResponse,
};
use api_xbox::auth::{DeviceCodeAuth, DeviceCodePoll, MsalAuth, StreamingCredentials, XboxProfile};
use api_xbox::stream::{Stream, StreamState};
use app::{App, AppCommand, AppState, InputCommand, NavigationCommand};
use settings::Locale;

#[used]
#[unsafe(export_name = "sceUserMainThreadStackSize")]
pub static SCE_USER_MAIN_THREAD_STACK_SIZE: u32 = 4 * 1024 * 1024;

#[used]
#[unsafe(export_name = "sceLibcHeapSize")]
pub static SCE_LIBC_HEAP_SIZE: u32 = 40 * 1024 * 1024;

#[used]
#[unsafe(export_name = "_newlib_heap_size_user")]
pub static NEWLIB_HEAP_SIZE_USER: u32 = 192 * 1024 * 1024;

mod fs_utils {
    use anyhow::{Context, Result};

    /// Removes `path` before writing - `std::fs::write` alone doesn't reliably truncate an
    /// existing file on the Vita's newlib filesystem.
    pub fn write_file_truncating(path: &str, data: impl AsRef<[u8]>) -> Result<()> {
        let _ = std::fs::remove_file(path);
        std::fs::write(path, data).with_context(|| format!("failed to write {path}"))
    }
}

mod floor_lab;
mod floor_policy;
fn main()->anyhow::Result<()>{
    let restart={
        let _app_util=safe_memory::AppUtil::initialize()?;
        floor_lab::run()?
    };
    if restart{
        #[cfg(target_os="vita")]
        {
            #[link(name="SceAppMgr_stub",kind="static")]
            unsafe extern "C"{fn sceAppMgrLoadExec(path:*const std::ffi::c_char,argv:*const *mut std::ffi::c_char,opt:*const std::ffi::c_void)->i32;}
            let rc=unsafe{sceAppMgrLoadExec(c"app0:eboot.bin".as_ptr(),std::ptr::null(),std::ptr::null())};
            // On failure, checkpoints remain. Relaunch manually to resume.
            eprintln!("B448 auto restart returned {rc:#x}; reopen laboratory");
        }
    }
    Ok(())
}
