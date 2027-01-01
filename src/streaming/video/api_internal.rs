//! Experimental live backend, from hardware-tested B437 internal_mode80.
use super::memory::CdramBlock;
use anyhow::{Result,ensure};
use std::{ffi::c_void,sync::{OnceLock,atomic::{AtomicBool,AtomicU64,Ordering}},time::Instant};
use vitasdk_sys::*;
// B457: optional native low delay on the existing internal Mode80 backend.
// Marker restores the exact B456 initialization path on next launch.
const LOW_DELAY_OFF:&str="ux0:data/green-vita/b457-low-delay-off";
static LOW_DELAY_REQUESTED:OnceLock<bool>=OnceLock::new();
static LOW_DELAY_ACTIVE:AtomicBool=AtomicBool::new(false);
fn low_delay_requested()->bool{*LOW_DELAY_REQUESTED.get_or_init(||!std::path::Path::new(LOW_DELAY_OFF).exists())}
pub(super) fn low_delay_active()->bool{LOW_DELAY_ACTIVE.load(Ordering::Acquire)}
pub(super) fn clear_low_delay(){LOW_DELAY_ACTIVE.store(false,Ordering::Release);}
#[link(name="SceVideodecLowDelay_stub",kind="static")]
unsafe extern "C"{
 fn sceVideodecSetConfig_ld(codec:SceVideodecType,mode:i32)->i32;
 fn sceAvcdecSetLowDelayModeNongameapp_ld(codec:SceVideodecType,mode:i32)->i32;
}
// Explicit public config mirrors upstream's proven ordering. Internal config2
// and mode80 remain mandatory; a rejected optional call never aborts init.
fn prepare_low_delay(){
 clear_low_delay();
 if !low_delay_requested(){crate::diagnostics::step("b457_low_delay","DISABLED_BY_MARKER");return;}
 let rc=unsafe{sceVideodecSetConfig_ld(SCE_VIDEODEC_TYPE_HW_AVCDEC,2)};
 crate::diagnostics::internal_api_event("low_delay_public_config2",rc,0);
}
pub(super) fn apply_low_delay(){
 if !low_delay_requested(){return;}
 let rc=unsafe{sceAvcdecSetLowDelayModeNongameapp_ld(SCE_VIDEODEC_TYPE_HW_AVCDEC,2)};
 crate::diagnostics::internal_api_event("low_delay_mode2",rc,0);
 LOW_DELAY_ACTIVE.store(rc==0,Ordering::Release);
 crate::diagnostics::step("b457_low_delay",if rc==0{"MODE2_ACCEPTED_INTERNAL_MODE80"}else{"MODE2_REJECTED_BASELINE"});
}
static BUSY:AtomicBool=AtomicBool::new(false);
static POISONED:AtomicBool=AtomicBool::new(false);
// Latched at decoder spawn. RGBA8888 uses the public decoder: B472 forced
// Internal Mode80 on that format, the synchronous call took ~16ms, and every
// full queue recreated the instance. NV12 keeps internal low-delay.
static USE_INTERNAL:AtomicBool=AtomicBool::new(true);
pub(crate) fn select_backend(quality:crate::settings::VideoQuality){
 let internal=quality!=crate::settings::VideoQuality::HighFidelity;
 USE_INTERNAL.store(internal,Ordering::Release);
 crate::diagnostics::step("b473_backend",if internal{"INTERNAL_NV12_LOW_DELAY"}else{"PUBLIC_RGBA_STABLE"});
}
pub(crate) fn enabled()->bool{USE_INTERNAL.load(Ordering::Acquire)}
pub(super) struct Lease;
impl Lease{pub(super) fn acquire()->Result<Self>{
 ensure!(!POISONED.load(Ordering::Acquire),"AVCDEC cleanup failed; restart GreenVita");
 ensure!(BUSY.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_ok(),"previous AVCDEC worker still active; retry after stream closes");
 if POISONED.load(Ordering::Acquire){BUSY.store(false,Ordering::Release);anyhow::bail!("AVCDEC cleanup failed; restart GreenVita");}
 Ok(Self)
}}
impl Drop for Lease{fn drop(&mut self){BUSY.store(false,Ordering::Release);}}
pub(super) fn poisoned()->bool{POISONED.load(Ordering::Acquire)}
pub(super) fn lifecycle(stage:&'static str,rc:i32){if rc<0{POISONED.store(true,Ordering::Release);crate::diagnostics::internal_api_event(stage,rc,0);}}
pub(super) struct FrameMemory(pub(super) Option<CdramBlock>);
impl Drop for FrameMemory{fn drop(&mut self){if poisoned(){if let Some(b)=self.0.take(){std::mem::forget(b);}}}}
static SUBMIT_N:AtomicU64=AtomicU64::new(0);static SUBMIT_US:AtomicU64=AtomicU64::new(0);
static GET_N:AtomicU64=AtomicU64::new(0);static GET_US:AtomicU64=AtomicU64::new(0);
pub(super) fn report(){let n=SUBMIT_N.swap(0,Ordering::Relaxed);let u=SUBMIT_US.swap(0,Ordering::Relaxed);let g=GET_N.swap(0,Ordering::Relaxed);let v=GET_US.swap(0,Ordering::Relaxed);crate::diagnostics::internal_api_window(n,u,g,v);}
 const MAX_BYTES:u32=64*1024*1024;
 #[repr(C)]
 pub(super) struct InternalControl{mem_buf:SceAvcdecBuf,mem_uid:SceUID,va_context:SceUIntVAddr,context_size:u32}
 #[cfg(target_pointer_width="32")]
 const _:()=assert!(std::mem::size_of::<InternalControl>()==20);

 #[link(name="SceAvcodec_stub",kind="static")]
 unsafe extern "C"{
  fn sceVideodecSetConfigInternal(codec:SceVideodecType,config:i32)->i32;
  fn sceAvcdecSetDecodeMode(codec:SceVideodecType,mode:i32)->i32;
  fn sceVideodecQueryMemSizeInternal(codec:SceVideodecType,query:*mut SceVideodecQueryInitInfo,size:*mut u32)->i32;
  fn sceVideodecInitLibraryWithUnmapMemInternal(codec:SceVideodecType,ctrl:*mut InternalControl,query:*mut SceVideodecQueryInitInfo)->i32;
  pub(super) fn sceAvcdecQueryDecoderMemSizeInternal(codec:SceVideodecType,query:*mut SceAvcdecQueryDecoderInfo,info:*mut SceAvcdecDecoderInfo)->i32;
  pub(super) fn sceAvcdecCreateDecoderInternal(codec:SceVideodecType,ctrl:*mut SceAvcdecCtrl,query:*mut SceAvcdecQueryDecoderInfo)->i32;
  fn sceAvcdecDecodeAuInternal(ctrl:*mut SceAvcdecCtrl,au:*mut SceAvcdecAu,state:*mut i32)->i32;
  fn sceAvcdecDecodeGetPictureWithWorkPictureInternal(ctrl:*mut SceAvcdecCtrl,pictures:*mut SceAvcdecArrayPicture,work:*mut SceAvcdecArrayPicture,state:*mut i32)->i32;
 }
 #[link(name="SceCodecEngine_stub",kind="static")]
 unsafe extern "C"{
  fn sceCodecEngineOpenUnmapMemBlock(ptr:*mut c_void,size:u32)->SceUID;
  fn sceCodecEngineCloseUnmapMemBlock(uid:SceUID)->i32;
  fn sceCodecEngineAllocMemoryFromUnmapMemBlock(uid:SceUID,size:u32,align:u32)->SceUIntVAddr;
  fn sceCodecEngineFreeMemoryFromUnmapMemBlock(uid:SceUID,address:SceUIntVAddr)->i32;
 }

pub(super) fn configure()->Result<()>{
 prepare_low_delay();
 unsafe{
 let r=sceVideodecSetConfigInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,2);crate::diagnostics::internal_api_event("config2",r,0);ensure!(r>=0,"SetConfigInternal: {r:#x}");
 let r=sceAvcdecSetDecodeMode(SCE_VIDEODEC_TYPE_HW_AVCDEC,0x80);crate::diagnostics::internal_api_event("mode80",r,0);ensure!(r>=0,"SetDecodeMode: {r:#x}");
 }Ok(())
}
pub(super) struct CodecMemory{block:Option<CdramBlock>,uid:SceUID,va:SceUIntVAddr}
impl CodecMemory{
 fn allocate(size:u32)->Result<Self>{
 ensure!(size>0&&size<=MAX_BYTES,"invalid internal codec memory size {size}");
 let block=CdramBlock::allocate_phycont("gv_internal_codec",size)?;
 ensure!((block.ptr as usize)%(1024*1024)==0,"codec PHYCONT base not 1MiB aligned");
 let uid=unsafe{sceCodecEngineOpenUnmapMemBlock(block.ptr.cast(),block.capacity())};
 crate::diagnostics::internal_api_event("map_open",uid,block.capacity());ensure!(uid>0,"CodecEngineOpenUnmapMemBlock: {uid:#x}");
 let va=unsafe{sceCodecEngineAllocMemoryFromUnmapMemBlock(uid,size,256*1024)};
 if va==0{let r=unsafe{sceCodecEngineCloseUnmapMemBlock(uid)};lifecycle("map_close",r);if r<0{std::mem::forget(block);}anyhow::bail!("CodecEngineAllocMemoryFromUnmapMemBlock returned zero");}
 Ok(Self{block:Some(block),uid,va})
 }
}
impl Drop for CodecMemory{fn drop(&mut self){
 if !poisoned(){unsafe{lifecycle("map_free",sceCodecEngineFreeMemoryFromUnmapMemBlock(self.uid,self.va));if !poisoned(){lifecycle("map_close",sceCodecEngineCloseUnmapMemBlock(self.uid));}}}
 if poisoned(){if let Some(b)=self.block.take(){std::mem::forget(b);}}
}}
pub(super) fn init_internal(info:SceVideodecQueryInitInfoHwAvcdec)->Result<CodecMemory>{
 unsafe{
 let mut query:SceVideodecQueryInitInfo=std::mem::zeroed();query.hwAvc=info;
 let mut size=0u32;let r=sceVideodecQueryMemSizeInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut query,&mut size);
 crate::diagnostics::internal_api_event("query_context",r,size);ensure!(r>=0&&size>0&&size<=MAX_BYTES,"QueryMemSizeInternal: {r:#x} bytes={size}");
 super::memory::release_reserved_decoder_cdram();
 let mem=CodecMemory::allocate(size)?;
 let mut ctrl:InternalControl=std::mem::zeroed();ctrl.va_context=mem.va;ctrl.context_size=size;
 let r=sceVideodecInitLibraryWithUnmapMemInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut ctrl,&mut query);
 crate::diagnostics::internal_api_event("init_library",r,size);
 if r<0{lifecycle("init_library_failed",r);anyhow::bail!("InitLibraryWithUnmapMemInternal: {r:#x}");}Ok(mem)
 }}
pub(super) fn decode(ctrl:&mut SceAvcdecCtrl,au:&mut SceAvcdecAu,out:&mut SceAvcdecArrayPicture,state:&mut i32,pull:bool)->Result<i32>{
 unsafe{
 if !pull{
 let at=Instant::now();let r=sceAvcdecDecodeAuInternal(ctrl,au,state);
 SUBMIT_N.fetch_add(1,Ordering::Relaxed);SUBMIT_US.fetch_add(at.elapsed().as_micros()as u64,Ordering::Relaxed);
 ensure!(r>=0,"DecodeAuInternal: {r:#x}");
 }
 let mut wp:SceAvcdecPicture=std::mem::zeroed();let mut ptr=&mut wp as *mut _;
 let mut work=SceAvcdecArrayPicture{numOfOutput:0,numOfElm:0,pPicture:&mut ptr};
 let at=Instant::now();let r=sceAvcdecDecodeGetPictureWithWorkPictureInternal(ctrl,out,&mut work,state);
 GET_N.fetch_add(1,Ordering::Relaxed);GET_US.fetch_add(at.elapsed().as_micros()as u64,Ordering::Relaxed);
 ensure!(work.numOfOutput==0,"unexpected internal work-picture output");Ok(r)
 }}
