use std::sync::atomic::{AtomicU32,Ordering::Relaxed};
pub static FORMAT:AtomicU32=AtomicU32::new(0); // 0 BGR565, 1 NV12, 2 RGBA8888
pub static MEMORY:AtomicU32=AtomicU32::new(0); // 0 baseline, 1 CDRAM only, 2 PHYCONT only
pub static DECODER_CORE:AtomicU32=AtomicU32::new(0x40000);
pub static AFFINITY_RESULT:AtomicU32=AtomicU32::new(u32::MAX);
pub static FEED_PERCENT:AtomicU32=AtomicU32::new(0); // 0 B386, otherwise backlog only
pub fn nv12()->bool{FORMAT.load(Relaxed)==1}
pub fn rgba8888()->bool{FORMAT.load(Relaxed)==2}
pub fn memory()->u32{MEMORY.load(Relaxed)}
pub fn core()->i32{DECODER_CORE.load(Relaxed) as i32}
pub fn feed_floor(base:u64,period:u64,queued:usize,age:u64)->u64{
 let p=FEED_PERCENT.load(Relaxed) as u64;
 if p==0||queued<2||age<period.saturating_mul(2){base}else{base.min(period*p.clamp(60,90)/100)}
}
