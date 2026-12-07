//! B435 lab-only native codec interfaces. No fallback; do not link in stable.
 //! ABI evidence: prior GreenVita b544976a2165a049052ac8083b8d303ced078961
 //! (OpenNOW MPL-2.0 ancestry) and independent wiliwili/VitaIPTV declarations.
 //! Both independent C projects use the 20-byte control and four-argument get.
 use super::memory::CdramBlock;
 use anyhow::{Result,ensure};
 use std::{ffi::c_void,sync::atomic::Ordering::Relaxed,time::Instant};
 use vitasdk_sys::*;
 use crate::floor_policy as trace;
 const MAX_BYTES:u32=64*1024*1024;
 #[repr(C)]
 pub(super) struct InternalControl{mem_buf:SceAvcdecBuf,mem_uid:SceUID,va_context:SceUIntVAddr,context_size:u32}
 #[cfg(target_pointer_width="32")]
 const _:()=assert!(std::mem::size_of::<InternalControl>()==20);
 unsafe extern "C"{
  #[link_name="sceAvcdecSetLowDelayModeNongameapp_ld"]
  fn set_low_delay(codec:SceVideodecType,mode:i32)->i32;
 }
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
  unsafe{
   if trace::internal(){let r=sceVideodecSetConfigInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,2);trace::API_CONFIG_RC.store(r as u32 as u64,Relaxed);ensure!(r>=0,"SetConfigInternal: {r:#x}");}
   if trace::mode80(){let r=sceAvcdecSetDecodeMode(SCE_VIDEODEC_TYPE_HW_AVCDEC,0x80);trace::API_MODE_RC.store(r as u32 as u64,Relaxed);ensure!(r>=0,"SetDecodeMode: {r:#x}");}
   if trace::lowdelay(){let r=set_low_delay(SCE_VIDEODEC_TYPE_HW_AVCDEC,0);trace::API_LOW_RC.store(r as u32 as u64,Relaxed);ensure!(r>=0,"SetLowDelayModeNongameapp: {r:#x}");}
  }Ok(())
 }
 pub(super) struct CodecMemory{_block:CdramBlock,uid:SceUID,va:SceUIntVAddr}
 impl CodecMemory{
  fn allocate(size:u32)->Result<Self>{
   ensure!(size>0&&size<=MAX_BYTES,"invalid internal codec memory size {size}");
   // Physically contiguous memory, 1 MiB allocation granularity.
   // Mapping via the undocumented CodecEngine API is a separate test:
   // successful allocation alone does not prove mapping compatibility.
   let block=CdramBlock::allocate_phycont("gv_api_lab_codec",size)
    .map_err(|e|anyhow::anyhow!("codec allocation requested={size} pool=PHYCONT_NC: {e:#}"))?;
   ensure!((block.ptr as usize)%(1024*1024)==0,"codec PHYCONT base not 1MiB aligned");
   trace::API_CODEC_BYTES.store(block.capacity()as u64,Relaxed);
   let uid=unsafe{sceCodecEngineOpenUnmapMemBlock(block.ptr.cast(),block.capacity())};
   ensure!(uid>0,"CodecEngineOpenUnmapMemBlock pool=PHYCONT_NC bytes={}: {uid:#x}",block.capacity());
   let va=unsafe{sceCodecEngineAllocMemoryFromUnmapMemBlock(uid,size,256*1024)};
   if va==0{unsafe{trace::lifecycle(sceCodecEngineCloseUnmapMemBlock(uid));}anyhow::bail!("CodecEngineAllocMemoryFromUnmapMemBlock pool=PHYCONT_NC requested={size} returned zero");}
   trace::API_CODEC_BYTES.store(block.capacity()as u64,Relaxed);
   Ok(Self{_block:block,uid,va})
  }
 }
 impl Drop for CodecMemory{fn drop(&mut self){unsafe{trace::lifecycle(sceCodecEngineFreeMemoryFromUnmapMemBlock(self.uid,self.va));trace::lifecycle(sceCodecEngineCloseUnmapMemBlock(self.uid));}}}
 pub(super) fn init_internal(info:SceVideodecQueryInitInfoHwAvcdec)->Result<CodecMemory>{
  unsafe{
   let mut query:SceVideodecQueryInitInfo=std::mem::zeroed();query.hwAvc=info;
   let mut size=0u32;
   let r=sceVideodecQueryMemSizeInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut query,&mut size);
   ensure!(r>=0&&size>0&&size<=MAX_BYTES,"QueryMemSizeInternal: {r:#x} bytes={size}");
   super::memory::release_reserved_decoder_cdram();
   let mem=CodecMemory::allocate(size)?;
   let mut ctrl:InternalControl=std::mem::zeroed();ctrl.va_context=mem.va;ctrl.context_size=size;
   let r=sceVideodecInitLibraryWithUnmapMemInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut ctrl,&mut query);
   ensure!(r>=0,"InitLibraryWithUnmapMemInternal: {r:#x}");
   Ok(mem)
  }
 }
 pub(super) fn decode(ctrl:&mut SceAvcdecCtrl,au:&mut SceAvcdecAu,out:&mut SceAvcdecArrayPicture,state:&mut i32,pull:bool)->Result<i32>{
  unsafe{
   if !pull{
    let at=Instant::now();let r=sceAvcdecDecodeAuInternal(ctrl,au,state);
    trace::API_SUBMIT_N.fetch_add(1,Relaxed);trace::API_SUBMIT_US.fetch_add(at.elapsed().as_micros()as u64,Relaxed);
    // No hidden retry, swallowed invalid-stream code, or dummy AU.
    ensure!(r>=0,"DecodeAuInternal: {r:#x}");
   }
   // Zero work outputs requested. Keep a valid pointer array, as VitaIPTV does.
   let mut wp:SceAvcdecPicture=std::mem::zeroed();let mut ptr=&mut wp as *mut _;
   let mut work=SceAvcdecArrayPicture{numOfOutput:0,numOfElm:0,pPicture:&mut ptr};
   let at=Instant::now();let r=sceAvcdecDecodeGetPictureWithWorkPictureInternal(ctrl,out,&mut work,state);
   trace::API_GET_N.fetch_add(1,Relaxed);trace::API_GET_US.fetch_add(at.elapsed().as_micros()as u64,Relaxed);
   ensure!(work.numOfOutput==0,"unexpected internal work-picture output");
   Ok(r)
  }
 }
