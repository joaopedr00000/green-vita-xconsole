//! PS Vita hardware H.264 decoder (`sceVideodec`/`sceAvcdec`).
use super::memory::{CdramBlock, release_reserved_decoder_cdram};
use super::{DecoderConfig, VideoTextureTarget};
use anyhow::{Result, bail};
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
        let ret = unsafe { sceVideodecInitLibrary(SCE_VIDEODEC_TYPE_HW_AVCDEC, &init_info) };
        if ret < 0 {
            if module_loaded {
                unsafe {
                    sceSysmoduleUnloadModule(SCE_SYSMODULE_AVCDEC);
                }
            }
            bail!("sceVideodecInitLibrary failed: {ret:#x}");
        }

        Ok(Self { module_loaded })
    }
}

impl Drop for AvcdecLibrary {
    fn drop(&mut self) {
        unsafe {
            sceVideodecTermLibrary(SCE_VIDEODEC_TYPE_HW_AVCDEC);
            if self.module_loaded {
                sceSysmoduleUnloadModule(SCE_SYSMODULE_AVCDEC);
            }
        }
    }
}

struct AvcdecDecoder(SceAvcdecCtrl);

impl Drop for AvcdecDecoder {
    fn drop(&mut self) {
        unsafe {
            sceAvcdecDeleteDecoder(&mut self.0);
        }
    }
}

pub struct ModernDecoder {
    decoder: AvcdecDecoder,
    _frame_memory: CdramBlock,
    _library: AvcdecLibrary,
    width: u32,
    height: u32,
    last_color_info: Option<[u8; 4]>,
}

impl ModernDecoder {
    pub fn new(config:DecoderConfig)->Result<Self>{
        release_reserved_decoder_cdram();
        let mut last=None;
        for (refs,phy) in [(AVCDEC_NUM_REF_FRAMES,true),(AVCDEC_NUM_REF_FRAMES,false)]{
            match Self::try_new(config,refs,phy){
                Ok(d)=>return Ok(d),
                Err(e)=>{
                    eprintln!("AVCDEC initialization refs={refs} phycont={phy}: {e:#}");
                    crate::diagnostics::decoder_allocation_attempt(refs,phy,false,0);
                    last=Some(e);
                }
            }
        }
        Err(last.expect("two attempts"))
    }
    pub(super) fn try_new(config: DecoderConfig,refs:u32,phy:bool) -> Result<Self> {
        unsafe {
            let library = AvcdecLibrary::initialize(config.decode_width, config.decode_height,refs)?;

            let query = SceAvcdecQueryDecoderInfo {
                horizontal: config.decode_width,
                vertical: config.decode_height,
                numOfRefFrames: refs,
            };
            let mut decoder_info = SceAvcdecDecoderInfo { frameMemSize: 0 };
            let ret = sceAvcdecQueryDecoderMemSize(
                SCE_VIDEODEC_TYPE_HW_AVCDEC,
                &query,
                &mut decoder_info,
            );
            if ret < 0 {
                bail!("sceAvcdecQueryDecoderMemSize failed: {ret:#x}");
            }
            if decoder_info.frameMemSize==0{bail!("AVCDEC returned zero frame memory");}
            // Release the startup reservation only AFTER the SDL renderer exists and
            // the library/query have succeeded. B403's first legacy case did this;
            // B404 called try_new directly and retained the entire CDRAM reserve.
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
            let ret =
                sceAvcdecCreateDecoder(SCE_VIDEODEC_TYPE_HW_AVCDEC, &mut decoder_control, &query);
            if ret < 0 {
                bail!("sceAvcdecCreateDecoder failed: {ret:#x}");
            }
            let decoder = AvcdecDecoder(decoder_control);
            crate::diagnostics::decoder_allocation_attempt(refs,phy,true,frame_memory.capacity());
            crate::diagnostics::decoder_config_info(config.decode_width,config.decode_height,config.output_width,config.output_height,refs,phy);

            Ok(Self {
                decoder,
                _frame_memory: frame_memory,
                _library: library,
                width: config.output_width,
                height: config.output_height,
                last_color_info: None,
            })
        }
    }

    /// Decodes one Access Unit. Returns None when the hardware produces no picture yet.
    pub fn decode(
        &mut self,
        access_unit: &mut Vec<u8>,
        direct_target: VideoTextureTarget,
        input_pts:u64,
    ) -> Result<Option<u64>> {
        self.decode_with_padding(access_unit,direct_target,input_pts,64)
    }
    pub(super) fn decode_with_padding(&mut self,access_unit:&mut Vec<u8>,direct_target:VideoTextureTarget,input_pts:u64,padding:usize)->Result<Option<u64>>{
        let input_size=super::lab_transform::pad(access_unit,padding).map_err(anyhow::Error::msg)?;
        let r=self.decode_input(access_unit,input_size,input_pts,input_pts,&[direct_target])?;
        Ok(r[0].map(|(pts,_)|pts))
    }
    /// Up to three independent output surfaces using the public array API.
    /// The backing ES includes an initialized tail, but es.size excludes it.
    pub(super) fn decode_input(&mut self,es:&mut [u8],size:u32,pts:u64,dts:u64,targets:&[VideoTextureTarget])->Result<[Option<(u64,usize)>;3]>{
        if size==0{bail!("zero size requires explicit pull_picture");}
        self.decode_impl(es,size,pts,dts,targets,false)
    }
    /// Experimental empty-unit pull: no new compressed picture or timestamp.
    /// Copy last submitted PTS/DTS as in the Vitaki public API experiment.
    /// A null ES pointer is passed only through this explicit lab entry point.
    pub(super) fn pull_picture(&mut self,pts:u64,dts:u64,target:VideoTextureTarget)->Result<Option<u64>>{
        let r=self.decode_impl(&mut [],0,pts,dts,&[target],true)?;
        Ok(r[0].map(|(id,_)|id))
    }
    fn decode_impl(&mut self,es:&mut [u8],size:u32,pts:u64,dts:u64,targets:&[VideoTextureTarget],pull:bool)->Result<[Option<(u64,usize)>;3]>{
        if !(1..=3).contains(&targets.len())||(!pull&&(size==0||es.len().saturating_sub(size as usize)<64))||(pull&&(size!=0||!es.is_empty()||targets.len()!=1)){bail!("invalid lab buffers");}
        for (i,t) in targets.iter().enumerate(){
            if t.ptr==0||t.pitch%2!=0||t.pitch/2<self.width||t.pitch.checked_mul(self.height).is_none_or(|n|n>t.capacity){bail!("invalid output target");}
            for u in &targets[..i]{if t.ptr<u.ptr.saturating_add(u.capacity as usize)&&u.ptr<t.ptr.saturating_add(t.capacity as usize){bail!("overlapping output slots");}}
        }
        unsafe {
            let au=SceAvcdecAu{
                pts:SceVideodecTimeStamp{upper:(pts>>32)as u32,lower:pts as u32},
                dts:SceVideodecTimeStamp{upper:(dts>>32)as u32,lower:dts as u32},
                es:SceAvcdecBuf{pBuf:if pull{std::ptr::null_mut()}else{es.as_mut_ptr().cast::<c_void>()},size},
            };
            let mut pictures:[SceAvcdecPicture;3]=std::array::from_fn(|i|{
                let t=targets[i.min(targets.len()-1)];
                let output_ptr=t.ptr as *mut u8;
                let output_pitch=t.pitch/2;
            SceAvcdecPicture {
                size: size_of::<SceAvcdecPicture>() as u32,
                frame: SceAvcdecFrame {
                    pixelType: OUTPUT_PIXEL_FORMAT,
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
                    pPicture: [output_ptr.cast(), std::ptr::null_mut()],
                },
                info: std::mem::zeroed(),
            }
            });
            if pull{pictures[0].info.pts.upper=u32::MAX;pictures[0].info.pts.lower=u32::MAX;}
            let mut pointers:[*mut SceAvcdecPicture;3]=std::array::from_fn(|i|&mut pictures[i] as *mut SceAvcdecPicture);
            let original=pointers;
            let mut array=SceAvcdecArrayPicture{numOfOutput:0,numOfElm:targets.len() as _,pPicture:pointers.as_mut_ptr()};
            let ret=sceAvcdecDecode(&self.decoder.0,&au,&mut array);
            if ret<0{bail!("sceAvcdecDecode failed: {ret:#x}");}
            let n=array.numOfOutput as usize;
            if n>targets.len(){bail!("output count exceeds supplied slots");}
            let mut out=[None;3];let mut seen=[false;3];
            for k in 0..n{
                let Some(slot)=original[..targets.len()].iter().position(|&p|p==pointers[k])else{bail!("unknown picture pointer");};
                if seen[slot]{bail!("duplicate picture pointer");}seen[slot]=true;
                let pic=&pictures[slot];let target=targets[slot];
                if pull&&pic.info.pts.upper==u32::MAX&&pic.info.pts.lower==u32::MAX{bail!("pull returned unchanged PTS sentinel");}
                if pic.frame.pPicture[0] as usize!=target.ptr||pic.frame.framePitch.checked_mul(2)!=Some(target.pitch){bail!("output pointer or pitch changed");}
                let color=[pic.info.colourPrimaries,pic.info.transferCharacteristics,pic.info.matrixCoefficients,pic.info.videoFullRangeFlag];
                if self.last_color_info!=Some(color){crate::diagnostics::decoder_color_info(color,0);self.last_color_info=Some(color);}
                out[k]=Some((((pic.info.pts.upper as u64)<<32)|pic.info.pts.lower as u64,slot));
            }
            Ok(out)
        }
    }
}

// SAFETY: the CDRAM blocks and decoder handle have no thread affinity in the underlying SCE API -
// this is only ever moved once (into `VideoDecodeWorker`'s thread), never accessed concurrently.
unsafe impl Send for ModernDecoder {}

