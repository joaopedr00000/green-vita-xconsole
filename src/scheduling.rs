//! B462 controlled scheduler experiment. No decoder, RTC, clock or pacing changes.
use std::sync::atomic::{AtomicU8,Ordering};
static ARM:AtomicU8=AtomicU8::new(0);
static AUDIO:AtomicU8=AtomicU8::new(0);
static INPUT:AtomicU8=AtomicU8::new(0);
static RENDER:AtomicU8=AtomicU8::new(0);
static PATH:AtomicU8=AtomicU8::new(0);
pub(crate) const ARM_SECS:u64=90;
pub(crate) const LAB_SECS:u64=4*ARM_SECS;
pub(crate) fn arm()->u8{ARM.load(Ordering::Acquire)}
pub(crate) fn set_arm(v:u8){ARM.store(v.min(3),Ordering::Release);}
pub(crate) fn set_path(home:bool){PATH.store(if home{2}else{1},Ordering::Release);}
pub(crate) fn phase(seconds:u64)->Option<u8>{(seconds<LAB_SECS).then_some((seconds/ARM_SECS) as u8)}
pub(crate) fn relocate(a:u8)->bool{a&1!=0}
pub(crate) fn boost(a:u8)->bool{a&2!=0}
pub(crate) fn name(a:u8)->&'static str{match a{0=>"RC3_BASELINE",1=>"DECODER_ISOLATION",2=>"RENDER_PRIORITY",_=>"COMBINED"}}
fn code(a:u8,ok:bool)->u8{1+a*2+u8::from(!ok)}
fn status(v:u8,a:u8)->&'static str{if v==code(a,true){"OK"}else if v==code(a,false){"FAILED"}else{"PENDING"}}
pub(crate) fn snapshot()->String{
 let a=arm();format!("b462_arm={} path={} audio={} input={} render={}",name(a),match PATH.load(Ordering::Acquire){1=>"CLOUD",2=>"HOME",_=>"UNKNOWN"},status(AUDIO.load(Ordering::Acquire),a),status(INPUT.load(Ordering::Acquire),a),status(RENDER.load(Ordering::Acquire),a))
}
#[cfg(target_os="vita")]
pub(crate) fn worker_update(audio:bool,seen:&mut u8){
 use vitasdk_sys::*;
 let a=arm();if *seen==a{return;}
 let mask=if relocate(a){SCE_KERNEL_CPU_MASK_USER_0|SCE_KERNEL_CPU_MASK_USER_1}else if audio{SCE_KERNEL_CPU_MASK_USER_2}else{SCE_KERNEL_CPU_MASK_USER_0|SCE_KERNEL_CPU_MASK_USER_2};
 let rc=unsafe{sceKernelChangeThreadCpuAffinityMask(sceKernelGetThreadId(),mask as i32)};
 let result=if audio{&AUDIO}else{&INPUT};
 result.store(code(a,rc>=0),Ordering::Release);
 *seen=a;
 crate::diagnostics::step(if audio{"b462_audio_affinity"}else{"b462_input_affinity"},if rc>=0{"APPLIED"}else{"FAILED"});
}
#[cfg(not(target_os="vita"))]
pub(crate) fn worker_update(_audio:bool,_seen:&mut u8){}
/// Relative, conservative change only when the original priority is a normal
/// numerical user priority; don't assume the OS accepts a hardcoded realtime value.
fn target_priority(original:i32)->Option<i32>{
    (113..=191).contains(&original).then_some((original-8).max(112))
}
pub(crate) struct RenderPriority{original:i32,seen:u8,changed:bool}
impl RenderPriority{
 pub(crate) fn new()->Self{
    #[cfg(target_os="vita")]let original=unsafe{vitasdk_sys::sceKernelGetThreadCurrentPriority()};
    #[cfg(not(target_os="vita"))]let original=0;
    Self{original,seen:255,changed:false}
 }
 pub(crate) fn update(&mut self){
    let a=arm();if self.seen==a{return;}
    #[cfg(target_os="vita")]{
        use vitasdk_sys::*;
        let desired=if boost(a){target_priority(self.original)}else{Some(self.original)};
        let ok=if let Some(p)=desired{
            if p==self.original&&!self.changed{p>0}else{
                let rc=unsafe{sceKernelChangeThreadPriority(sceKernelGetThreadId(),p)};
                if rc>=0{self.changed=p!=self.original;}
                rc>=0&&unsafe{sceKernelGetThreadCurrentPriority()}==p
            }
        }else{false};
        RENDER.store(code(a,ok),Ordering::Release);
        crate::diagnostics::step("b462_render_priority",if ok{"APPLIED"}else{"FAILED_OR_UNSUPPORTED"});
    }
    self.seen=a;
 }
}
impl Drop for RenderPriority{
 fn drop(&mut self){
    #[cfg(target_os="vita")]if self.changed{
        let _=unsafe{vitasdk_sys::sceKernelChangeThreadPriority(vitasdk_sys::sceKernelGetThreadId(),self.original)};
    }
 }
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn phase_bounds(){for(s,a)in[(0,Some(0)),(89,Some(0)),(90,Some(1)),(180,Some(2)),(270,Some(3)),(359,Some(3)),(360,None)]{assert_eq!(phase(s),a);}}
 #[test]fn independent_arms(){assert!(!relocate(0)&&!boost(0));assert!(relocate(1)&&!boost(1));assert!(!relocate(2)&&boost(2));assert!(relocate(3)&&boost(3));}
 #[test]fn priority_bounds(){assert_eq!(target_priority(128),Some(120));assert_eq!(target_priority(115),Some(112));assert_eq!(target_priority(112),None);assert_eq!(target_priority(-1),None);assert_eq!(target_priority(0x10000100),None);}
 #[test]fn ack_is_arm_specific(){assert_eq!(status(code(1,true),1),"OK");assert_eq!(status(code(1,false),1),"FAILED");assert_eq!(status(code(1,true),2),"PENDING");}
}
