//! PS Vita hardware H.264 decoder (`sceVideodec`/`sceAvcdec`).
use super::memory::{CdramBlock, release_reserved_decoder_cdram};
use super::{DecoderConfig, VideoTextureTarget};
use anyhow::{Result, bail};
use super::api_internal as internal;
use std::os::raw::c_void;
use vitasdk_sys::*;

// The idea of reducing the reference frames came from MattKC on his Vanilla project
// Make sure to check it out, good content :)
const AVCDEC_NUM_REF_FRAMES: u32 = super::AVCDEC_NUM_REF_FRAMES;
// AVCDEC and SDL's Vita GXM renderer both support RGB565 natively. At 960x544 this halves the
// decoder-to-texture traffic from roughly 2 MiB to 1 MiB per frame, which matters at 60 FPS.
const OUTPUT_BYTES_PER_PIXEL: u32 = 2;
const OUTPUT_PIXEL_FORMAT: u32 = SCE_AVCDEC_PIXELFORMAT_RGBA565 as u32;

struct AvcdecLibrary {
    module_loaded: bool,
    codec_memory:Option<internal::CodecMemory>,
}

impl AvcdecLibrary {
    fn initialize(width: u32, height: u32, refs:u32) -> Result<Self> {
        let module_loaded = unsafe {
            let loaded_before = sceSysmoduleIsLoaded(SCE_SYSMODULE_AVCDEC);
            let ret = sceSysmoduleLoadModule(SCE_SYSMODULE_AVCDEC);
            if ret >= 0 {
                true
            } else if ret as u32 == SCE_SYSMODULE_ERROR_INVALID_VALUE {
                eprintln!(
                    "sceSysmoduleLoadModule(SCE_SYSMODULE_AVCDEC=0x{SCE_SYSMODULE_AVCDEC:x}) returned {ret:#x}; continuing with SceVideodec imports; is_loaded_before={loaded_before:#x}",
                );
                false
            } else {
                bail!(
                    "sceSysmoduleLoadModule(SCE_SYSMODULE_AVCDEC=0x{SCE_SYSMODULE_AVCDEC:x}) failed: {ret:#x}; is_loaded_before={loaded_before:#x}",
                );
            }
        };

        let init_info = SceVideodecQueryInitInfoHwAvcdec {
            size: size_of::<SceVideodecQueryInitInfoHwAvcdec>() as u32,
            horizontal: width,
            vertical: height,
            numOfRefFrames: refs,
            numOfStreams: 1,
        };
        let result=(||->Result<Option<internal::CodecMemory>>{
            if internal::enabled(){
                internal::configure()?;
                let memory=internal::init_internal(init_info)?;
                internal::apply_low_delay(); // library initialized; no decoder handle yet
                Ok(Some(memory))
            }else{
                let ret=unsafe{sceVideodecInitLibrary(SCE_VIDEODEC_TYPE_HW_AVCDEC,&init_info)};
                if ret<0{bail!("sceVideodecInitLibrary failed: {ret:#x}");}
                Ok(None)
            }
        })();
        match result{
            Ok(codec_memory)=>Ok(Self{module_loaded,codec_memory}),
            Err(e)=>{if module_loaded&&!internal::poisoned(){unsafe{sceSysmoduleUnloadModule(SCE_SYSMODULE_AVCDEC);}}Err(e)}
        }
    }
}

impl Drop for AvcdecLibrary {
    fn drop(&mut self) {
        internal::clear_low_delay();
        unsafe {
            if !internal::poisoned(){internal::lifecycle("term_library",sceVideodecTermLibrary(SCE_VIDEODEC_TYPE_HW_AVCDEC));}
            drop(self.codec_memory.take());
            if self.module_loaded&&!internal::poisoned(){internal::lifecycle("unload_module",sceSysmoduleUnloadModule(SCE_SYSMODULE_AVCDEC));}
        }
    }
}

struct AvcdecDecoder(SceAvcdecCtrl,bool);

impl Drop for AvcdecDecoder {
    fn drop(&mut self) {
        unsafe {
            if self.1 { self.1=false; internal::lifecycle("delete_decoder",sceAvcdecDeleteDecoder(&mut self.0)); }
        }
    }
}

pub struct PublicDecoder {
    decoder: AvcdecDecoder,
    _library: AvcdecLibrary,
    _frame_memory: internal::FrameMemory,
    width: u32,
    height: u32,
    last_color_info: Option<[u8; 4]>,
    picture_state:i32,
    api_window:super::timing::ApiWindow,
    _lease:internal::Lease,
}

impl PublicDecoder {
    pub fn new(config:DecoderConfig)->Result<Self>{
        if internal::enabled(){return Self::try_new(config,AVCDEC_NUM_REF_FRAMES,true);}
        let mut last=None;
        for (refs,phy) in [(AVCDEC_NUM_REF_FRAMES,false),(AVCDEC_NUM_REF_FRAMES,true)]{
            match Self::try_new(config,refs,phy){
                Ok(d)=>return Ok(d),
                Err(e)=>{
                    eprintln!("AVCDEC initialization refs={refs} phycont={phy}: {e:#}");
                    crate::diagnostics::decoder_allocation_attempt(refs,phy,false,0);
                    last=Some(e);
                }
            }
        }
        release_reserved_decoder_cdram();
        Err(last.expect("two attempts"))
    }
    fn try_new(config: DecoderConfig,refs:u32,phy:bool) -> Result<Self> {
        let lease=internal::Lease::acquire()?;
        unsafe {
            let library = AvcdecLibrary::initialize(config.decode_width, config.decode_height,refs)?;

            let mut query = SceAvcdecQueryDecoderInfo {
                horizontal: config.decode_width,
                vertical: config.decode_height,
                numOfRefFrames: refs,
            };
            let mut decoder_info = SceAvcdecDecoderInfo { frameMemSize: 0 };
            let ret=if internal::enabled(){internal::sceAvcdecQueryDecoderMemSizeInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut query,&mut decoder_info)}else{sceAvcdecQueryDecoderMemSize(SCE_VIDEODEC_TYPE_HW_AVCDEC,&query,&mut decoder_info)};
            if ret < 0 {
                bail!("sceAvcdecQueryDecoderMemSize failed: {ret:#x}");
            }
            if decoder_info.frameMemSize==0||decoder_info.frameMemSize>64*1024*1024{bail!("AVCDEC invalid frame memory {}",decoder_info.frameMemSize);}
            // Match the successful B405/B406 reservation ordering.
            release_reserved_decoder_cdram();
            let frame_memory=if phy{CdramBlock::allocate_phycont("xcloud_hw_video_phy",decoder_info.frameMemSize)?}
                else{CdramBlock::allocate("xcloud_hw_video_frame",decoder_info.frameMemSize)?};
            let mut decoder_control = SceAvcdecCtrl {
                handle: 0,
                frameBuf: SceAvcdecBuf {
                    pBuf: frame_memory.ptr.cast(),
                    size: if phy{frame_memory.capacity()}else{decoder_info.frameMemSize},
                },
            };
            let ret=if internal::enabled(){internal::sceAvcdecCreateDecoderInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut decoder_control,&mut query)}else{sceAvcdecCreateDecoder(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut decoder_control,&query)};
            if internal::enabled(){crate::diagnostics::internal_api_event("create_decoder",ret,frame_memory.capacity());}
            if ret < 0 {
                bail!("sceAvcdecCreateDecoder failed: {ret:#x}");
            }
            let decoder = AvcdecDecoder(decoder_control,true);
            crate::diagnostics::decoder_allocation_attempt(refs,phy,true,frame_memory.capacity());
            crate::diagnostics::decoder_config_info(config.decode_width,config.decode_height,config.output_width,config.output_height,refs,phy);

            Ok(Self {
                decoder,
                _library: library,
                _frame_memory: internal::FrameMemory(Some(frame_memory)),
                width: config.output_width,
                height: config.output_height,
                last_color_info: None,
                picture_state:0,
                api_window:Default::default(),
                _lease:lease,
            })
        }
    }

    // B460: keep the native library, mode 0x80 configuration, codec mapping,
    // PHYCONT frame memory and exclusive lease. Only replace the instance.
    // A failed delete poisons the lease as before; never free uncertain memory.
    fn restart_instance(&mut self,config:DecoderConfig)->Result<()>{
        anyhow::ensure!(internal::enabled() && !internal::poisoned() && self.decoder.1,"internal decoder unavailable");
        let memory=self._frame_memory.0.as_ref().ok_or_else(||anyhow::anyhow!("missing retained frame memory"))?;
        let mut query=SceAvcdecQueryDecoderInfo{horizontal:config.decode_width,vertical:config.decode_height,numOfRefFrames:AVCDEC_NUM_REF_FRAMES};
        let mut control=SceAvcdecCtrl{handle:0,frameBuf:SceAvcdecBuf{pBuf:memory.ptr.cast(),size:memory.capacity()}};
        self.decoder.1=false;
        let rc=unsafe{sceAvcdecDeleteDecoder(&mut self.decoder.0)};
        internal::lifecycle("b460_delete_instance",rc);
        crate::diagnostics::internal_api_event("b460_delete_instance",rc,0);
        anyhow::ensure!(rc>=0,"instance deletion failed: {rc:#x}");
        let rc=unsafe{internal::sceAvcdecCreateDecoderInternal(SCE_VIDEODEC_TYPE_HW_AVCDEC,&mut control,&mut query)};
        crate::diagnostics::internal_api_event("b460_create_instance",rc,memory.capacity());
        anyhow::ensure!(rc>=0,"internal instance recreation failed: {rc:#x}");
        self.decoder=AvcdecDecoder(control,true);
        self.picture_state=0;
        self.api_window=Default::default();
        self.last_color_info=None;
        Ok(())
    }

    /// Decodes one Access Unit. Returns None when the hardware produces no picture yet.
    pub fn decode(
        &mut self,
        access_unit: &mut Vec<u8>,
        direct_target: VideoTextureTarget,
        input_pts:u64,
    ) -> Result<Option<u64>> {
        let input_size=super::timing::pad_access_unit(access_unit).map_err(anyhow::Error::msg)?;
        self.decode_impl(access_unit.as_mut_ptr().cast(),input_size,direct_target,input_pts,false)
    }
    // B410: explicit public empty-AU call, not a synthetic coded picture.
    fn pull_picture(&mut self,target:VideoTextureTarget,pts:u64)->Result<Option<u64>>{
        self.decode_impl(std::ptr::null_mut(),0,target,pts,true)
    }
    fn decode_impl(&mut self,input:*mut c_void,input_size:u32,direct_target:VideoTextureTarget,input_pts:u64,pull:bool)->Result<Option<u64>>{
        unsafe {
            let mut au = SceAvcdecAu {
                pts: SceVideodecTimeStamp {
                    upper: (input_pts >> 32) as u32,
                    lower: input_pts as u32,
                },
                dts: SceVideodecTimeStamp {
                    upper: (input_pts >> 32) as u32,
                    lower: input_pts as u32,
                },
                es: SceAvcdecBuf {
                    pBuf: input,
                    size: input_size,
                },
            };

            let output_ptr = direct_target.ptr as *mut u8;
            let quality=direct_target.quality;
            let yuv=quality==crate::settings::VideoQuality::LowLatency;
            let bpp=quality.bytes_per_pitch_pixel();
            let output_pitch=direct_target.pitch/bpp;
            let output_capacity=direct_target.capacity;
            let required=|pitch:u32|pitch.checked_mul(bpp).and_then(|bytes|quality.required_bytes(bytes,self.width,self.height));
            if quality.required_bytes(direct_target.pitch,self.width,self.height).is_none_or(|n|n>output_capacity){
                bail!("invalid {} video target pitch or capacity",quality.name());
            }
            let pixel_type=match quality{
                crate::settings::VideoQuality::Stable=>OUTPUT_PIXEL_FORMAT,
                crate::settings::VideoQuality::LowLatency=>SCE_AVCDEC_PIXELFORMAT_YUV420_PACKED_RASTER as u32,
                crate::settings::VideoQuality::HighFidelity=>SCE_AVCDEC_PIXELFORMAT_RGBA8888 as u32,
            };
            if output_pitch < self.width {
                bail!(
                    "direct video texture pitch {output_pitch} is smaller than {}",
                    self.width
                );
            }

            // NV12 uses a tightly packed, even-sized Y plane followed by interleaved UV.
            // required_bytes above already checks the complete 1.5-plane capacity.
            let chroma=if yuv{
                let offset=direct_target.pitch.checked_mul(self.height).ok_or_else(||anyhow::anyhow!("invalid NV12 plane offset"))?;
                output_ptr.add(offset as usize).cast()
            }else{std::ptr::null_mut()};
            let mut picture = SceAvcdecPicture {
                size: size_of::<SceAvcdecPicture>() as u32,
                frame: SceAvcdecFrame {
                    pixelType: pixel_type,
                    framePitch: output_pitch,
                    frameWidth: self.width,
                    frameHeight: self.height,
                    horizontalSize: self.width,
                    verticalSize: self.height,
                    frameCropLeftOffset: 0,
                    frameCropRightOffset: 0,
                    frameCropTopOffset: 0,
                    frameCropBottomOffset: 0,
                    opt: SceAvcdecFrameOption {
                        rgba: SceAvcdecFrameOptionRGBA {
                            alpha: 0xff,
                            cscCoefficient: 0,
                            reserved: [0; 14],
                        },
                    },
                    pPicture: [output_ptr.cast(), chroma],
                },
                info: std::mem::zeroed(),
            };
            if pull||internal::enabled(){picture.info.pts.upper=u32::MAX;picture.info.pts.lower=u32::MAX;}
            let mut picture_ptr: *mut SceAvcdecPicture = &mut picture;
            let mut array_picture = SceAvcdecArrayPicture {
                numOfOutput: 0,
                numOfElm: 1,
                pPicture: &mut picture_ptr,
            };

            let ret=if internal::enabled(){internal::decode(&mut self.decoder.0,&mut au,&mut array_picture,&mut self.picture_state,pull,&mut self.api_window)?}else{sceAvcdecDecode(&self.decoder.0,&au,&mut array_picture)};
            if ret < 0 {
                bail!("sceAvcdecDecode failed: {ret:#x}");
            }
            if array_picture.numOfOutput > 1 { bail!("invalid single-output picture count"); }
            if array_picture.numOfOutput == 0 {
                return Ok(None);
            }

            if (pull||internal::enabled()) && (picture_ptr!=&mut picture as *mut SceAvcdecPicture || (picture.info.pts.upper==u32::MAX && picture.info.pts.lower==u32::MAX)){bail!("invalid pull output pointer or PTS");}
            // `framePitch` is in pixels. Validate the complete byte size before trusting the
            // decoder-provided pitch to write into the SDL texture.
            if (internal::enabled()||quality!=crate::settings::VideoQuality::Stable) && (picture.frame.framePitch!=output_pitch || picture.frame.pixelType!=pixel_type){bail!("unexpected {} video output layout",quality.name());}
            if internal::enabled()&&yuv&&(picture.frame.pPicture[0]!=output_ptr.cast()||picture.frame.pPicture[1]!=chroma||picture.frame.frameWidth!=self.width||picture.frame.frameHeight!=self.height){
                bail!("unexpected internal NV12 output plane pointers or dimensions");
            }
            let output_len=required(picture.frame.framePitch).ok_or_else(||anyhow::anyhow!("invalid decoded pitch"))?;
            if output_len > output_capacity {
                bail!(
                    "sceAvcdecDecode produced pitch requiring {output_len} bytes, but output buffer has {} bytes",
                    output_capacity
                );
            }
            let color = [picture.info.colourPrimaries, picture.info.transferCharacteristics,
                picture.info.matrixCoefficients, picture.info.videoFullRangeFlag];
            if self.last_color_info != Some(color) {
                crate::diagnostics::decoder_color_info(color, 0);
                self.last_color_info = Some(color);
            }
            Ok(Some(((picture.info.pts.upper as u64)<<32)|picture.info.pts.lower as u64))
        }
    }
}

// SAFETY: the CDRAM blocks and decoder handle have no thread affinity in the underlying SCE API -
// this is only ever moved once (into `VideoDecodeWorker`'s thread), never accessed concurrently.
unsafe impl Send for PublicDecoder {}

use std::time::Instant;
use crate::streaming::hud::DecodeStages;
use super::timing::{Pending,PtsClock};
#[derive(Clone,Copy)]
pub(super) struct FrameTiming{pub enqueued:Instant,pub stages:DecodeStages,pub generation:u64}

pub struct HwVideoDecoder {
    backend: PublicDecoder,
    decode_size:(u32,u32),
    calls_by_result:super::timing::CallStats,
    pacing:super::timing::PaceStats,
    pending: Pending<(FrameTiming,Instant,u64)>,
    clock:PtsClock,period_us:u64,over_budget:u64,last_submit:Option<Instant>,empty_vcl:u64,empty_other:u64,
    seq:u64, outputs:u64, empty:u64, no_output:u32, peak_no_output:u32, peak_pending:usize,
    call_total_us:u64,call_max_us:u64,frame_lag_sum:u64,frame_lag_max:u64,matched:u64,wait_sum_us:u64,
    started:Instant,last_report:Instant,last_generation:Option<u64>,last_lag:Option<u64>,
    ever_output:bool,
    last_input_pts:u64,last_output_pts:Option<u64>,pull_stats:super::timing::PullStats,probe:super::timing::PullProbe,last_lag_log:Option<Instant>,last_empty_log:Option<Instant>,
    normalize_au:bool, au_stats:AuStats,
    home_accelerated:u64,home_saved_us:u64,
    home_internal_pull:super::timing::HomeInternalPull,
    rc30_pull:super::timing::Rc30Pull,
    b426_cloud_count:u64,b426_cloud_saved:u64,b426_home_count:u64,b426_home_saved:u64,
    b429_cloud_count:u64,b429_cloud_saved:u64,b429_home_count:u64,b429_home_saved:u64,
}
#[derive(Default)]
struct AuStats{applied:u64,bypassed:u64,disabled:u64,input_bytes:u64,es_bytes:u64,prep_us:u64,prep_max_us:u64}
impl HwVideoDecoder {
    pub fn new(config:DecoderConfig)->Result<Self>{
        let backend=PublicDecoder::new(config)?;
        Ok(Self::from_backend(backend,config))
    }
    fn from_backend(backend:PublicDecoder,config:DecoderConfig)->Self{
        crate::diagnostics::step("lab_decoder",if internal::enabled(){if internal::low_delay_active(){"INTERNAL_MODE80_B457_LOW_DELAY"}else{"INTERNAL_MODE80_B451_RC2"}}else{"PUBLIC_B406"});
        crate::diagnostics::step("b426_recovery_30","ACTIVE_BACKLOG_ONLY");
        crate::diagnostics::step("b429_recovery_60","QUEUE8_BACKLOG_ONLY");
        let normalize_au=!std::path::Path::new("ux0:data/green-vita/b362-original-au").exists();
        crate::diagnostics::step("au_normalization",if normalize_au{"AUD_MIN2048_ENABLED"}else{"DISABLED_BY_MARKER"});
        Self{backend,decode_size:(config.decode_width,config.decode_height),calls_by_result:Default::default(),pacing:Default::default(),pending:Pending::new(),clock:PtsClock::default(),period_us:0,over_budget:0,last_submit:None,empty_vcl:0,empty_other:0,seq:0,outputs:0,empty:0,no_output:0,peak_no_output:0,peak_pending:0,
            call_total_us:0,call_max_us:0,frame_lag_sum:0,frame_lag_max:0,matched:0,wait_sum_us:0,
            started:Instant::now(),last_report:Instant::now(),last_generation:None,last_lag:None,
            ever_output:false,last_input_pts:0,last_output_pts:None,pull_stats:Default::default(),probe:Default::default(),last_lag_log:None,last_empty_log:None,normalize_au,au_stats:Default::default(),home_accelerated:0,home_saved_us:0,home_internal_pull:Default::default(),rc30_pull:Default::default(),b426_cloud_count:0,b426_cloud_saved:0,b426_home_count:0,b426_home_saved:0,b429_cloud_count:0,b429_cloud_saved:0,b429_home_count:0,b429_home_saved:0}
    }
    pub(super) fn restart_in_place(mut self,config:DecoderConfig)->Result<Self>{
        self.backend.restart_instance(config)?;
        // Reset ALL per-instance software timing, PTS, pacing and pull state.
        // No stale PTS or stale-generation pictures can cross the IDR boundary.
        let normalize=self.normalize_au;
        let mut fresh=Self::from_backend(self.backend,config);
        fresh.normalize_au=normalize;
        Ok(fresh)
    }
    pub(super) fn disable_au_normalization(&mut self){self.normalize_au=false;}
    pub(super) fn au_normalization_enabled(&self)->bool{self.normalize_au}
    pub(super) fn decode_size(&self)->(u32,u32){self.decode_size}
    pub(super) fn rc_active(&self)->bool{internal::enabled()&&self.normalize_au&&matches!(crate::settings::requested_video_quality(),crate::settings::VideoQuality::LowLatency)}
    pub(super) fn feed_wait_us(&mut self,period:u64,queued:usize,age:u64,idr:bool)->u64{
        let Some(at)=self.last_submit else{return 0;};
        let elapsed=at.elapsed().as_micros() as u64;
        let old=super::timing::recovery_floor_us(period,self.seq,queued,age);
        let base=old.saturating_sub(elapsed);
        let floor30=super::timing::b426_recovery_30_floor(old,period,self.seq,queued,age,idr);
        let wait30=floor30.saturating_sub(elapsed);
        if wait30<base{self.b426_cloud_count=self.b426_cloud_count.saturating_add(1);self.b426_cloud_saved=self.b426_cloud_saved.saturating_add(base-wait30);}
        let wait=super::timing::rc_floor(super::timing::b429_recovery_60_floor(floor30,period,self.seq,queued,age,idr),period,self.seq,queued,age,idr,false,self.rc_active(),Some(self.period_us)).saturating_sub(elapsed);
        if wait<wait30{self.b429_cloud_count=self.b429_cloud_count.saturating_add(1);self.b429_cloud_saved=self.b429_cloud_saved.saturating_add(wait30-wait);}
        wait
    }
    pub(super) fn home_feed_wait_us(&mut self,period:u64,queued:usize,age:u64,raw:Option<u64>,idr:bool)->u64{
        let Some(at)=self.last_submit else{return 0;};
        let elapsed=at.elapsed().as_micros() as u64;
        let base=super::timing::recovery_floor_us(period,self.seq,queued,age).saturating_sub(elapsed);
        let old=super::timing::home_b422_floor_us(period,self.seq,queued,age,raw,idr);
        let old_wait=old.saturating_sub(elapsed);
        let floor30=super::timing::b426_recovery_30_floor(old,period,self.seq,queued,age,idr);
        let wait30=floor30.saturating_sub(elapsed);
        if wait30<old_wait{self.b426_home_count=self.b426_home_count.saturating_add(1);self.b426_home_saved=self.b426_home_saved.saturating_add(old_wait-wait30);}
        let wait=super::timing::rc_floor(super::timing::b429_recovery_60_floor(floor30,period,self.seq,queued,age,idr),period,self.seq,queued,age,idr,true,self.rc_active(),raw).saturating_sub(elapsed);
        if wait<wait30{self.b429_home_count=self.b429_home_count.saturating_add(1);self.b429_home_saved=self.b429_home_saved.saturating_add(wait30-wait);}
        if wait<base{self.home_accelerated=self.home_accelerated.saturating_add(1);self.home_saved_us=self.home_saved_us.saturating_add(base-wait);}
        wait
    }
    pub(super) fn generation_changed(&self,generation:u64)->bool{self.last_generation.is_some_and(|g|g!=generation)}
    pub(super) fn pull_plan(&mut self,period:u64,raw:Option<u64>,age:u64,home:bool,queued:usize)->Option<(u64,bool)>{
        if !self.ever_output||!self.normalize_au{return None;}
        if self.rc_active(){if period==33333{return self.rc30_pull.plan(self.seq,self.pending.len(),period,raw,self.last_submit.map_or(0,|at|at.elapsed().as_micros()as u64),age,queued);}if period==16667{return self.home_internal_pull.rc60(home,self.seq,self.pending.len(),period,raw,age,queued);}}
        if internal::enabled()&&period==16667{
            if let Some(plan)=super::timing::hybrid_internal_recovery(self.seq,self.pending.len(),period){return Some(plan);}
            return self.home_internal_pull.delay(home,true,self.seq,self.pending.len(),period,raw,age,queued).map(|d|(d,true));
        }
        self.probe.delay(self.seq,self.pending.len(),period,raw,age)
    }
    pub(super) fn rc30_recovering(&self,period:u64)->bool{period==33333&&self.rc_active()&&self.pending.len()>=2&&(27000..=40000).contains(&self.period_us)}
    pub(super) fn rc30_skip(&mut self,period:u64,why:u8){if period==33333&&self.rc_active(){self.rc30_pull.skip(why);}}
    pub(super) fn pull_skipped(&mut self,probe:bool){self.pull_stats.skipped+=1;if probe{self.pull_stats.probe_skipped+=1;}}
    pub(super) fn pull_output_busy(&mut self){self.pull_skipped(true);self.pull_stats.probe_output_busy+=1;}
    pub(super) fn pull(&mut self,target:VideoTextureTarget,generation:u64,probe:bool,delay:u64,wait_us:u64,feed_period:u64)->Result<Option<FrameTiming>>{
        let before=self.pending.len();
        let rc30=feed_period==33333&&self.rc_active()&&probe&&before>=1&&(27000..=40000).contains(&self.period_us);
        if !self.ever_output||!self.normalize_au||self.generation_changed(generation)||self.pending.len()<(if rc30{1}else if probe{2}else{3}){return Ok(None);}
        let home_fast=internal::enabled()&&probe&&self.pending.len()==2&&(13000..=20000).contains(&self.period_us);
        let started=Instant::now();let r=self.backend.pull_picture(target,self.last_input_pts);let elapsed=started.elapsed().as_micros() as u64;
        self.pull_stats.calls+=1;self.pull_stats.total_us+=elapsed;self.pull_stats.max_us=self.pull_stats.max_us.max(elapsed);
        if probe{self.pull_stats.probes+=1;if let Some(i)=super::timing::PROBE_DELAYS.iter().position(|&v|v==delay){self.pull_stats.arm_calls[i]+=1;self.pull_stats.arm_us[i]+=elapsed;self.pull_stats.arm_wait_us[i]+=wait_us;}}
        let id=match r{Ok(Some(id))=>id,Ok(None)=>{self.pull_stats.empty+=1;if probe{self.pull_stats.probe_empty+=1;if rc30{self.rc30_pull.observe(self.seq,before,before,false,elapsed);}else if home_fast{self.home_internal_pull.observe(self.seq,false,elapsed);}else{self.probe.observe(self.seq,delay,None,elapsed,wait_us);}}return Ok(None);},Err(e)=>{self.pull_stats.errors+=1;return Err(e);}};
        if self.last_output_pts.is_some_and(|old|id<=old){self.pull_stats.errors+=1;bail!("pull PTS duplicate or reversed");}
        let Some((mut original,submitted,ordinal))=self.pending.take(id)else{self.pull_stats.errors+=1;bail!("pull PTS not pending");};
        if original.generation!=generation{self.pull_stats.errors+=1;bail!("pull PTS wrong generation");}
        self.last_output_pts=Some(id);self.pull_stats.pictures+=1;if probe{self.pull_stats.probe_pictures+=1;if let Some(i)=super::timing::PROBE_DELAYS.iter().position(|&v|v==delay){self.pull_stats.arm_pictures[i]+=1;}}self.no_output=0;
        let lag=self.seq.saturating_sub(ordinal);self.frame_lag_sum=self.frame_lag_sum.saturating_add(lag);self.frame_lag_max=self.frame_lag_max.max(lag);self.matched+=1;
        if self.last_lag!=Some(lag){if self.last_lag_log.is_none_or(|t|t.elapsed().as_secs()>=2){crate::diagnostics::decoder_lag_change(self.last_lag,lag,self.pending.len());self.last_lag_log=Some(Instant::now());}self.last_lag=Some(lag);}
        original.stages.verified=true;original.stages.decoder_age_us=submitted.elapsed().as_micros() as u64;original.stages.decoder_pending=self.pending.len() as u32;if self.pending.len()==1{self.pull_stats.one_pending+=1;}
        if probe{let age=original.enqueued.elapsed().as_micros() as u64;if rc30{self.rc30_pull.observe(self.seq,before,self.pending.len(),true,elapsed);if before>=2&&self.pending.len()<=1{crate::diagnostics::step("b451_pull30","DRAIN_RETURNED_TO_SINGLE");};}else if home_fast{self.home_internal_pull.observe(self.seq,true,elapsed);}else{self.probe.observe(self.seq,delay,Some(age),elapsed,wait_us);}if let Some(i)=super::timing::PROBE_DELAYS.iter().position(|&v|v==delay){self.pull_stats.arm_age_us[i]+=age;if age<66_666&&elapsed<=super::timing::PULL_BUDGET_US{self.pull_stats.arm_useful[i]+=1;}}}
        if original.stages.decoder_age_us>100_000{self.over_budget+=1;}
        self.wait_sum_us=self.wait_sum_us.saturating_add(original.stages.decoder_age_us.saturating_sub(original.stages.decode_us));
        Ok(Some(original))
    }
    pub fn decode(&mut self,data:&mut Vec<u8>,target:VideoTextureTarget,mut timing:FrameTiming,rtp_timestamp:u32,period:Option<u64>,nal_mask:u32,feed_period_us:u64,paced_wait_us:u64)->Result<Option<FrameTiming>>{
        self.last_generation=Some(timing.generation);
        self.seq=self.seq.saturating_add(1);
        let pts=self.clock.next(rtp_timestamp,Some(feed_period_us));self.last_input_pts=pts;
        let new_period=period.unwrap_or(0);if (27000..=40000).contains(&new_period)!=(27000..=40000).contains(&self.period_us){self.rc30_pull.reset_lanes();self.home_internal_pull=Default::default();}self.period_us=new_period;
        let started=Instant::now();
        let gap_us=self.last_submit.replace(started).map_or(0,|v|started.saturating_duration_since(v).as_micros() as u64);
        self.pacing.record(gap_us,feed_period_us,paced_wait_us);
        let bytes=data.len();
        self.au_stats.input_bytes+=bytes as u64;
        if self.normalize_au{
            let prep=Instant::now();
            match super::au_normalize::normalize(data){
                super::au_normalize::Normalized::Applied=>self.au_stats.applied+=1,
                super::au_normalize::Normalized::Bypassed=>self.au_stats.bypassed+=1,
            }
            let elapsed=prep.elapsed().as_micros() as u64;
            self.au_stats.prep_us+=elapsed;self.au_stats.prep_max_us=self.au_stats.prep_max_us.max(elapsed);
        }else{self.au_stats.disabled+=1;}
        self.au_stats.es_bytes+=data.len() as u64;
        let returned=self.backend.decode(data,target,pts)?;
        let call_us=started.elapsed().as_micros() as u64;
        self.calls_by_result.record(returned.is_some(),call_us);
        timing.stages.decode_us=call_us;
        self.pending.push(pts,(timing,started,self.seq));
        self.call_total_us=self.call_total_us.saturating_add(call_us);
        self.call_max_us=self.call_max_us.max(call_us);
        let result=if let Some(id)=returned{
            if internal::enabled()&&self.last_output_pts.is_some_and(|old|id<=old){bail!("internal output PTS duplicate or reversed");}
            self.outputs+=1;self.no_output=0;
            if !self.ever_output{
                self.ever_output=true;
                crate::diagnostics::decoder_startup_info(self.seq,self.pending.len(),self.started.elapsed().as_micros() as u64);
            }
            if let Some((mut original,submitted,ordinal))=self.pending.take(id){
                self.last_output_pts=Some(self.last_output_pts.map_or(id,|old|old.max(id)));
                let lag=self.seq.saturating_sub(ordinal);
                if self.last_lag!=Some(lag){
                    if self.last_lag_log.is_none_or(|t|t.elapsed().as_secs()>=2){crate::diagnostics::decoder_lag_change(self.last_lag,lag,self.pending.len());self.last_lag_log=Some(Instant::now());}
                    self.last_lag=Some(lag);
                }
                self.frame_lag_sum=self.frame_lag_sum.saturating_add(lag);
                self.frame_lag_max=self.frame_lag_max.max(lag);self.matched+=1;
                original.stages.verified=true;
                original.stages.decoder_age_us=submitted.elapsed().as_micros() as u64;
                original.stages.decoder_pending=self.pending.len() as u32;if self.pending.len()==1{self.pull_stats.one_pending+=1;}
                if original.stages.decoder_age_us>100_000{self.over_budget+=1;}
                self.wait_sum_us=self.wait_sum_us.saturating_add(original.stages.decoder_age_us.saturating_sub(original.stages.decode_us));
                if original.generation==timing.generation{Some(original)}else{None}
            }else{
                // Do not publish unknown pre-resync output as a current picture.
                if internal::enabled(){bail!("internal output PTS not pending");}
                None
            }
        }else{
            self.empty+=1;if super::timing::has_vcl(nal_mask){self.empty_vcl+=1;}else{self.empty_other+=1;}
            self.no_output=self.no_output.saturating_add(1);
            self.peak_no_output=self.peak_no_output.max(self.no_output);
            // Log the first no-output event after warmup; no speculative frame skips.
            if self.seq<=8 || (self.ever_output && self.no_output==1 && self.last_empty_log.is_none_or(|t|t.elapsed().as_secs()>=2)){
                self.last_empty_log=Some(Instant::now());
                crate::diagnostics::decoder_empty_info(self.seq,self.pending.len(),call_us);
                crate::diagnostics::decoder_cadence_input(self.seq,pts,self.period_us,gap_us,nal_mask,bytes);
            }
            None
        };
        self.peak_pending=self.peak_pending.max(self.pending.len());
        if self.last_report.elapsed().as_secs()>=5{
            if internal::enabled(){crate::diagnostics::internal_api_window(std::mem::take(&mut self.backend.api_window));}
            let calls=self.outputs+self.empty;
            let lag_x100=self.frame_lag_sum.saturating_mul(100)/self.matched.max(1);
            super::metrics::record_decoder_window(super::metrics::DecoderWindow{
                pending:self.pending.len() as u64,lag_x100,call_us:self.call_total_us/calls.max(1),
                wait_us:self.wait_sum_us/self.matched.max(1),matched:self.matched,
                calls,period_us:self.period_us,over_budget:self.over_budget,at:Some(Instant::now()),
            });
            crate::diagnostics::decoder_buffer_info(self.outputs,self.empty,self.peak_no_output,self.pending.len(),self.peak_pending,self.call_total_us/calls.max(1),self.call_max_us,lag_x100,self.frame_lag_max);
            crate::diagnostics::decoder_cadence_window(self.period_us,self.over_budget,self.matched,self.empty_vcl,self.empty_other);
            crate::diagnostics::decoder_calls_by_result(&self.calls_by_result);
            crate::diagnostics::decoder_pacing_window(&self.pacing,feed_period_us);
            if self.home_accelerated>0{crate::diagnostics::home_catchup_window(feed_period_us,self.home_accelerated,self.home_saved_us);self.home_accelerated=0;self.home_saved_us=0;}
            if self.b426_cloud_count>0{crate::diagnostics::b426_recovery_window(false,self.b426_cloud_count,self.b426_cloud_saved);self.b426_cloud_count=0;self.b426_cloud_saved=0;}
            if self.b426_home_count>0{crate::diagnostics::b426_recovery_window(true,self.b426_home_count,self.b426_home_saved);self.b426_home_count=0;self.b426_home_saved=0;}
            if self.b429_cloud_count>0{crate::diagnostics::b429_recovery_window(false,self.b429_cloud_count,self.b429_cloud_saved);self.b429_cloud_count=0;self.b429_cloud_saved=0;}
            if self.b429_home_count>0{crate::diagnostics::b429_recovery_window(true,self.b429_home_count,self.b429_home_saved);self.b429_home_count=0;self.b429_home_saved=0;}
            let ps=&self.pull_stats;
            crate::diagnostics::decoder_pull_window(ps,self.pending.len());
            let rc30_window=std::mem::take(&mut self.rc30_pull.window);if rc30_window.max_pending>0||rc30_window.cadence_block>0||rc30_window.no_pending>0{crate::diagnostics::rc30_window(&rc30_window,self.pending.len(),self.rc30_pull.phase(self.pending.len()));}
            self.pull_stats=Default::default();
            let a=&self.au_stats;
            crate::diagnostics::decoder_au_window(a.applied,a.bypassed,a.disabled,a.input_bytes,a.es_bytes,a.prep_us,a.prep_max_us);
            self.au_stats=Default::default();
            self.pacing=Default::default();
            self.calls_by_result=Default::default();
            self.over_budget=0;self.empty_vcl=0;self.empty_other=0;
            self.last_report=Instant::now();self.outputs=0;self.empty=0;self.peak_no_output=self.no_output;
            self.peak_pending=self.pending.len();self.call_total_us=0;self.call_max_us=0;
            self.frame_lag_sum=0;self.frame_lag_max=0;self.matched=0;self.wait_sum_us=0;
        }
        Ok(result)
    }
}
