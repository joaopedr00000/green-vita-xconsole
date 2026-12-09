//! B424 isolated public AVCDEC instrumentation. No private API or changed codec data.
use std::sync::{Mutex,atomic::{AtomicU64,Ordering::Relaxed}};
static MODE:AtomicU64=AtomicU64::new(0); // 0 control, 1 no pull, 2 fixed depth2, 3 fixed depth1, 4 recovery
static FAST:AtomicU64=AtomicU64::new(4000);
static SLOW:AtomicU64=AtomicU64::new(12000);
pub static PULL_CALLS:AtomicU64=AtomicU64::new(0);
pub static PULL_PICTURES:AtomicU64=AtomicU64::new(0);
pub static PULL_ERRORS:AtomicU64=AtomicU64::new(0);
pub static PTS_ERRORS:AtomicU64=AtomicU64::new(0);
#[derive(Clone,Copy,Default)]
pub struct Cell{pub n:u64,pub pictures:u64,pub errors:u64,pub sum_us:u64,pub max_us:u64}
#[derive(Clone)]
pub struct Trace{pub pull:[[Cell;17];4],pub au:Cell,pub lag:[u64;9],pub skip_budget:u64,pub skip_busy:u64,pub skip_target:u64,pub skip_input:u64}
impl Trace{const fn new()->Self{const Z:Cell=Cell{n:0,pictures:0,errors:0,sum_us:0,max_us:0};Self{pull:[[Z;17];4],au:Z,lag:[0;9],skip_budget:0,skip_busy:0,skip_target:0,skip_input:0}}}
static TRACE:Mutex<Trace>=Mutex::new(Trace::new());
pub fn configure(mode:u64,fast:u64,slow:u64){
 RECOVERY_PACE.store(false,Relaxed);MODE.store(mode,Relaxed);FAST.store(fast,Relaxed);SLOW.store(slow,Relaxed);reset_api_trace();
 for a in [&PREPARE_N,&PREPARE_OK,&PREPARE_MAX_US,&RECREATE_N,&RECREATE_MAX_US]{a.store(0,Relaxed);}
 for a in [&PULL_CALLS,&PULL_PICTURES,&PULL_ERRORS,&PTS_ERRORS]{a.store(0,Relaxed);}
 *TRACE.lock().unwrap_or_else(|e|e.into_inner())=Trace::new();
}
pub fn trace()->Trace{TRACE.lock().unwrap_or_else(|e|e.into_inner()).clone()}
fn add(c:&mut Cell,elapsed:u64,picture:bool,error:bool){c.n+=1;c.pictures+=picture as u64;c.errors+=error as u64;c.sum_us=c.sum_us.saturating_add(elapsed);c.max_us=c.max_us.max(elapsed);}
pub fn record_au(elapsed:u64,picture:bool,error:bool){add(&mut TRACE.lock().unwrap_or_else(|e|e.into_inner()).au,elapsed,picture,error)}
pub fn record_pull(depth:usize,phase:u64,elapsed:u64,picture:bool,error:bool){let mut t=TRACE.lock().unwrap_or_else(|e|e.into_inner());add(&mut t.pull[depth.saturating_sub(1).min(3)][(phase/2000).min(16)as usize],elapsed,picture,error);}
pub fn record_lag(lag:u64){TRACE.lock().unwrap_or_else(|e|e.into_inner()).lag[lag.min(8)as usize]+=1;}
pub fn skip(kind:u8){let mut t=TRACE.lock().unwrap_or_else(|e|e.into_inner());match kind{0=>t.skip_budget+=1,1=>t.skip_busy+=1,2=>t.skip_target+=1,_=>t.skip_input+=1}}
pub fn recovery_floor(base:u64,period:u64,seq:u64,queued:usize,age:u64,mode:u64)->u64{
 let mode=if ultra(mode){21}else{mode};
 let pct=match (mode,period){(1|13|14|15|16|17|18|19|20|21,16667|33333)=>60,(4,16667|33333)=>60,(5,16667|33333)=>45,(6,16667|33333)=>75,(7|11,33333)=>60,(9|10,16667)=>60,(12,33333)=>45,_=>return base};
 if seq>=16&&queued>=1&&age>=period{base.min(period*pct/100)}else{base}
}
pub fn feed_floor(base:u64,period:u64,seq:u64,queued:usize,age:u64)->u64{let mode=MODE.load(Relaxed);let floor=recovery_floor(base,period,seq,queued,age,mode);if mode==119&&period==16667&&seq>=16{floor.min(period*adaptive_pace(queued,age,period)/100)}else if mode==126&&period==16667&&seq>=16&&RECOVERY_PACE.load(Relaxed){recovery_floor(base,period,seq,queued,age,103).min(period*75/100)}else if period==33333&&seq>=16&&matches!(mode,135|137){floor.min(period*75/100)}else{ultra_floor(floor,period,seq,mode)}}
// Lab-only capacity controls. Baseline stays byte-for-byte equivalent
// to the original admission limit, even though the underlying channel is 10.
pub fn queue_limit_for(base:usize,period:u64,mode:u64)->usize{
 let mode=if ultra(mode){21}else{mode};
 match (period,mode){(16667,1|5|6|7|8|9|13|14|15|16|17|18|19|20|21)=>base.max(8),(16667,10)=>base.max(10),(33333,11)=>base.max(6),_=>base}
}
pub fn queue_limit(base:usize,period:u64)->usize{queue_limit_for(base,period,MODE.load(Relaxed))}
pub fn forced_depth()->usize{if matches!(MODE.load(Relaxed),3|14){1}else{2}}
pub fn choose(original:Option<(u64,bool)>,seq:u64,pending:usize,period:u64,raw:Option<u64>,mode:u64,fast:u64,slow:u64,phase:u64)->Option<(u64,bool)>{
 if mode==1{return None;}
 if ultra(mode)||matches!(mode,17|18|19|20|21){return hybrid_plan(original,seq,pending,period,raw,fast,true);}
 if matches!(mode,14|15|16){
  if seq<32{return None;}
  let target=if mode==14{1}else{2};
  let delay=match (period,raw){(16667,Some(13000..=20000))=>fast,(33333,Some(27000..=40000))=>slow,_=>return None};
  return if pending==target{Some((delay,true))}else{None};
 }
 if seq<32||!matches!(mode,2|3){return original;}
 let target=if mode==3{1}else{2};
 let offset=match (period,raw){(16667,Some(13000..=20000))=>fast,(33333,Some(27000..=40000))=>slow,_=>return original};
 if pending==target{Some((offset.saturating_sub(phase),true))}else{original}
}
pub fn pull_plan(original:Option<(u64,bool)>,seq:u64,pending:usize,period:u64,raw:Option<u64>,phase:u64)->Option<(u64,bool)>{
 choose(original,seq,pending,period,raw,MODE.load(Relaxed),FAST.load(Relaxed),SLOW.load(Relaxed),phase)
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn guard(){assert_eq!(choose(None,31,1,16667,Some(16667),3,4000,12000,0),None);assert_eq!(choose(None,32,1,16667,Some(16667),3,4000,12000,1000),Some((3000,true)));assert_eq!(choose(None,32,1,16667,None,3,4000,12000,0),None);assert_eq!(choose(Some((2000,false)),32,3,16667,Some(16667),1,4000,12000,0),None);}
 #[test]fn recovery_only_under_pressure(){assert_eq!(recovery_floor(15000,16667,32,0,50000,4),15000);assert_eq!(recovery_floor(15000,16667,32,2,10000,4),15000);assert_eq!(recovery_floor(15000,16667,32,2,20000,4),10000);assert_eq!(recovery_floor(15000,16667,0,2,20000,4),15000);}
}

#[cfg(test)]mod b428_tests{use super::*;
 #[test]fn bounded_queue(){assert_eq!(queue_limit_for(6,16667,0),6);assert_eq!(queue_limit_for(6,16667,8),8);assert_eq!(queue_limit_for(6,16667,9),8);assert_eq!(queue_limit_for(6,16667,10),10);assert_eq!(queue_limit_for(4,33333,11),6);assert_eq!(queue_limit_for(4,33333,9),4);assert_eq!(queue_limit_for(6,16667,11),6);}
 #[test]fn guarded_cadence(){assert_eq!(recovery_floor(29999,33333,20,1,33333,7),19999);assert_eq!(recovery_floor(15000,16667,20,1,16667,7),15000);assert_eq!(recovery_floor(15000,16667,20,1,16667,9),10000);assert_eq!(recovery_floor(15000,16667,0,2,50000,9),15000);assert_eq!(recovery_floor(15000,16667,32,0,50000,9),15000);}
}

 // B435: one native API configuration per app process. Never change while a
 // decoder or codec library is alive. Public baseline remains mode zero.
 static API:AtomicU64=AtomicU64::new(0);
 pub const API_NAMES:[&str;6]=["public","public_lowdelay","public_mode80","public_mode80_lowdelay","internal_mode80","internal_mode80_lowdelay"];
 pub fn select_api(api:u64){assert!(api<API_NAMES.len()as u64);API.store(api,Relaxed);}
 pub fn api()->u64{API.load(Relaxed)}
 pub fn api_name()->&'static str{API_NAMES[api()as usize]}
 pub fn internal()->bool{api()>=4}
 pub fn lowdelay()->bool{matches!(api(),1|3|5)}
 pub fn mode80()->bool{api()>=2}
 pub static API_SUBMIT_US:AtomicU64=AtomicU64::new(0);
 pub static API_GET_US:AtomicU64=AtomicU64::new(0);
 pub static API_SUBMIT_N:AtomicU64=AtomicU64::new(0);
 pub static API_GET_N:AtomicU64=AtomicU64::new(0);
 pub static API_LIFECYCLE_ERRORS:AtomicU64=AtomicU64::new(0);
 pub static API_MODE_RC:AtomicU64=AtomicU64::new(u64::MAX);
 pub static API_LOW_RC:AtomicU64=AtomicU64::new(u64::MAX);
 pub static API_CONFIG_RC:AtomicU64=AtomicU64::new(u64::MAX);
 pub static API_CODEC_BYTES:AtomicU64=AtomicU64::new(0);
 pub static API_FRAME_BYTES:AtomicU64=AtomicU64::new(0);
 pub fn reset_api_trace(){for a in [&API_SUBMIT_US,&API_GET_US,&API_SUBMIT_N,&API_GET_N,&API_LIFECYCLE_ERRORS,&API_CODEC_BYTES,&API_FRAME_BYTES]{a.store(0,Relaxed);}for a in [&API_MODE_RC,&API_LOW_RC,&API_CONFIG_RC]{a.store(u64::MAX,Relaxed);}}
 pub fn lifecycle(rc:i32){if rc<0{API_LIFECYCLE_ERRORS.fetch_add(1,Relaxed);}}

 // Fixed delays after the ordinary get; existing worker deadline guard stays active.
 pub fn adaptive()->bool{ultra(MODE.load(Relaxed))||matches!(MODE.load(Relaxed),16|17|18|19|20|21)}
 #[derive(Default)]pub struct Adaptive{next:u64,misses:u8}
 impl Adaptive{
  pub fn ready(&self,seq:u64)->bool{seq>=self.next}
  pub fn observe(&mut self,seq:u64,picture:bool,us:u64){
   if us>8500{self.misses=5;self.next=seq.saturating_add(64);}
   else if picture{self.misses=0;self.next=seq.saturating_add(1);}
   else{self.misses=self.misses.saturating_add(1).min(5);self.next=seq.saturating_add(2u64<<self.misses.saturating_sub(1));}
  }
 }
 #[cfg(test)]mod b441_tests{use super::*;
 #[test]fn fixed_delays_and_depth(){for d in [0,1000,2000,4000,6000,8000]{assert_eq!(choose(None,32,1,16667,Some(16667),14,d,d,4000),Some((d,true)));assert_eq!(choose(None,32,2,33333,Some(33333),15,d,d,4000),Some((d,true)));assert_eq!(choose(None,32,1,33333,Some(33333),15,d,d,4000),None);}assert_eq!(choose(None,31,2,16667,Some(16667),15,0,0,0),None);}
 #[test]fn common_queue_and_floor(){for m in [1,5,6,9,13,14,15,16]{assert_eq!(queue_limit_for(6,16667,m),8);assert_eq!(recovery_floor(15000,16667,32,0,50000,m),15000);}assert_eq!(recovery_floor(15000,16667,32,2,20000,14),10000);}
 #[test]fn adaptive_backoff(){let mut a=Adaptive::default();a.observe(32,false,1000);assert!(!a.ready(33));assert!(a.ready(34));a.observe(34,false,1000);assert!(!a.ready(37));assert!(a.ready(38));a.observe(38,true,1000);assert!(a.ready(39));a.observe(39,true,9000);assert!(!a.ready(102));assert!(a.ready(103));}
 }

 // B442: never suppress the older >=3 recovery path because depth-two
 // speculation is backing off. Use one get per submitted AU, real input first.
 pub fn hybrid()->bool{ultra(MODE.load(Relaxed))||matches!(MODE.load(Relaxed),17|18|19|20|21)}
 pub fn watchdog()->bool{MODE.load(Relaxed)==19}
 pub fn dynamic_budget()->bool{refined(MODE.load(Relaxed))||matches!(MODE.load(Relaxed),18|19)}
 pub fn hybrid_plan(original:Option<(u64,bool)>,seq:u64,pending:usize,period:u64,raw:Option<u64>,delay:u64,ready:bool)->Option<(u64,bool)>{
  if period!=16667{return original;}
  if pending>=3&&seq>=16&&period==16667{return Some((if pending>=4{0}else{2000},false));}
  if pending==2&&seq>=32&&period==16667&&raw.is_some_and(|p|(13000..=20000).contains(&p))&&ready{return Some((delay,true));}
  if pending<=2{None}else{original}
 }
 // Conservative rolling maximum over recent actual get-only durations;
 // no lower reserve until eight measurements, never below 6ms.
 #[derive(Default)]pub struct Budget{recent:[u64;16],n:usize}
 impl Budget{
  pub fn observe(&mut self,us:u64){self.recent[self.n%16]=us;self.n=self.n.saturating_add(1);}
  pub fn reserve(&self)->u64{if refined(MODE.load(Relaxed)){self.refined_reserve()}else if self.n<8{8500}else{self.recent.iter().copied().max().unwrap_or(0).saturating_add(2000).max(6000)}}
  pub fn refined_reserve(&self)->u64{self.recent.iter().copied().max().unwrap_or(0).saturating_add(2000).max(7000)}
 }
 pub fn within_budget(period:u64,age:u64,queued:usize,delay:u64,reserve:u64)->bool{
  queued==0&&(period==16667||period==33333)&&period.saturating_sub(age)>=reserve.saturating_add(delay)
 }
 #[cfg(test)]mod b442_tests{use super::*;
 #[test]fn hybrid_never_loses_recovery(){assert_eq!(hybrid_plan(None,32,1,16667,Some(16667),2000,true),None);assert_eq!(hybrid_plan(None,32,2,16667,Some(16667),2000,true),Some((2000,true)));assert_eq!(hybrid_plan(None,32,2,16667,Some(16667),2000,false),None);for n in [3,4,8,9,20]{assert_eq!(hybrid_plan(None,32,n,16667,Some(16667),2000,false),Some((if n>=4{0}else{2000},false)));}assert_eq!(hybrid_plan(None,15,3,16667,Some(16667),2000,false),None);}
 #[test]fn budget_is_bounded_by_real_input(){let mut b=Budget::default();for _ in 0..8{b.observe(4200);}assert_eq!(b.reserve(),6200);assert!(within_budget(16667,6000,0,2000,b.reserve()));assert!(!within_budget(16667,6000,1,0,b.reserve()));b.observe(9000);assert_eq!(b.reserve(),11000);assert!(!within_budget(16667,6000,0,0,b.reserve()));}
 }

#[cfg(test)]mod b443_tests{use super::*;#[test]fn keep_thirty_policy(){for p in [None,Some((2000,false)),Some((12000,true))]{assert_eq!(hybrid_plan(p,80,2,33333,Some(33333),2000,false),p);}assert_eq!(hybrid_plan(None,80,4,16667,Some(16667),2000,false),Some((0,false)));}}

pub fn early_prepare()->bool{ultra(MODE.load(Relaxed))||MODE.load(Relaxed)==21}
pub static PREPARE_N:AtomicU64=AtomicU64::new(0);
pub static PREPARE_OK:AtomicU64=AtomicU64::new(0);
pub static PREPARE_MAX_US:AtomicU64=AtomicU64::new(0);
pub static RECREATE_N:AtomicU64=AtomicU64::new(0);
pub static RECREATE_MAX_US:AtomicU64=AtomicU64::new(0);
pub fn record_prepare(us:u64,ok:bool){PREPARE_N.fetch_add(1,Relaxed);PREPARE_OK.fetch_add(ok as u64,Relaxed);PREPARE_MAX_US.fetch_max(us,Relaxed);}
pub fn record_recreate(us:u64){RECREATE_N.fetch_add(1,Relaxed);RECREATE_MAX_US.fetch_max(us,Relaxed);}
#[cfg(test)]mod b444_tests{use super::*;#[test]fn identical_hybrid(){for p in [16667,33333]{for n in 0..10{let old=Some((3000,true));assert_eq!(choose(old,40,n,p,Some(p),17,2000,2000,4000),choose(old,40,n,p,Some(p),21,2000,2000,4000));assert_eq!(queue_limit_for(6,p,17),queue_limit_for(6,p,21));assert_eq!(recovery_floor(15000,p,40,3,50000,17),recovery_floor(15000,p,40,3,50000,21));}}}}

 // B446: no codec/API or queue capacity changes. Steady non-IDR spacing
 // only; inherited 60%-floor backlog recovery, startup and 30fps unchanged.
 pub fn ultra(mode:u64)->bool{(100..=137).contains(&mode)}
 pub fn pace_pct(mode:u64)->u64{match mode{100..=115=>[90,85,80,75][((mode-100)&3)as usize],116=>70,117=>65,118=>60,119..=122=>75,123=>55,124=>50,125=>45,126..=137=>60,_=>90}}
 pub fn immediate(mode:u64)->bool{mode==120||((100..=115).contains(&mode)&&((mode-100)&4)!=0)}
 pub fn refined(mode:u64)->bool{(100..=115).contains(&mode)&&((mode-100)&8)!=0}
 pub fn ultra_floor(base:u64,period:u64,seq:u64,mode:u64)->u64{
  if ultra(mode)&&period==16667&&seq>=16{base.min(period*pace_pct(mode)/100)}else{base}
 }
 #[cfg(test)]mod b446_tests{use super::*;
 #[test]fn candidate_matrix(){for m in 100..=115{assert_eq!(queue_limit_for(6,16667,m),8);assert_eq!(recovery_floor(15000,16667,32,1,20000,m),10000);assert_eq!(ultra_floor(10000,16667,32,m),10000);assert_eq!(ultra_floor(20000,16667,0,m),20000);assert_eq!(ultra_floor(29999,33333,32,m),29999);assert_eq!(choose(None,32,4,16667,Some(16667),m,2000,2000,0),Some((0,false)));}assert_eq!(ultra_floor(15000,16667,32,101),14166);assert_eq!(ultra_floor(15000,16667,32,102),13333);assert_eq!(ultra_floor(15000,16667,32,103),12500);assert!(immediate(104));assert!(!immediate(108));assert!(refined(108));}
 #[test]fn conservative_reserve(){let mut b=Budget::default();assert_eq!(b.refined_reserve(),7000);b.observe(4200);assert_eq!(b.refined_reserve(),7000);b.observe(9000);assert_eq!(b.refined_reserve(),11000);assert!(!within_budget(16667,6000,0,0,b.refined_reserve()));assert!(!within_budget(16667,0,1,0,7000));}
 }

// B447: keep 30fps/startup and inherited backlog recovery unchanged.
pub fn adaptive_pace(queued:usize,age:u64,period:u64)->u64{if queued>=2{65}else if queued>=1&&age>=period/2{70}else{75}}
pub fn present_gate(mode:u64,fps:u64)->u64{if mode==13||immediate(mode){0}else if fps==60{match mode{121=>5000,122=>2000,_=>10000}}else if fps==30&&matches!(mode,136|137){0}else{12000}}
#[cfg(test)]mod b447_tests{use super::*;#[test]fn modes(){for m in 116..=122{assert!(ultra(m));assert_eq!(queue_limit_for(6,16667,m),8);assert_eq!(ultra_floor(30000,33333,32,m),30000);assert_eq!(ultra_floor(20000,16667,0,m),20000);assert_eq!(recovery_floor(15000,16667,32,1,20000,m),10000);assert!(!refined(m));}assert_eq!(ultra_floor(15000,16667,32,116),11666);assert_eq!(ultra_floor(15000,16667,32,117),10833);assert_eq!(ultra_floor(15000,16667,32,118),10000);assert_eq!(adaptive_pace(0,0,16667),75);assert_eq!(adaptive_pace(1,10000,16667),70);assert_eq!(adaptive_pace(2,0,16667),65);assert_eq!(present_gate(120,60),0);assert_eq!(present_gate(121,60),5000);assert_eq!(present_gate(122,60),2000);assert_eq!(present_gate(103,60),10000);}}

// B448 lab-only recovery window. Restore the original Pace75 policy while
// the newly admitted IDR and its immediate dependents settle. No new native ABI.
static RECOVERY_PACE:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
pub fn set_recovery_pace(active:bool){RECOVERY_PACE.store(active,Relaxed);}
#[cfg(test)]mod b448_tests{use super::*;#[test]fn aggressive_modes(){for m in 123..=129{assert!(ultra(m));assert_eq!(queue_limit_for(6,16667,m),8);assert_eq!(ultra_floor(30000,33333,32,m),30000);assert_eq!(ultra_floor(20000,16667,0,m),20000);assert!(!immediate(m));assert!(!refined(m));}assert_eq!(ultra_floor(15000,16667,32,123),9166);assert_eq!(ultra_floor(15000,16667,32,124),8333);assert_eq!(ultra_floor(15000,16667,32,125),7500);}}

// B448: the real hybrid worker previously hardcoded 2000us. Only dedicated
// test modes vary the depth-two delay; depth>=3 remains unchanged.
pub fn hybrid_delay()->u64{match MODE.load(Relaxed){127=>0,128=>1000,_=>2000}}

// B449: native one-pending get-only probes, strictly on a confirmed 30fps
// source. Target phase is measured from actual AU submission start, not
// from end of the ordinary decode. No fake AUs and no flush of references.
pub fn mode30()->u64{MODE.load(Relaxed)}
pub fn phase30(mode:u64)->Option<u64>{match mode{130=>Some(8000),131=>Some(12000),132|137=>Some(16000),133=>Some(20000),134=>Some(24000),_=>None}}
pub fn plan30(mode:u64,seq:u64,pending:usize,period:u64,raw:Option<u64>,phase:u64,ready:bool)->Option<(u64,bool)>{if period!=33333||!matches!(raw,Some(27000..=40000))||seq<32||pending!=1||!ready{return None;}let target=phase30(mode)?;Some((target.saturating_sub(phase),true))}
pub fn depth_for(period:u64)->usize{if period==33333&&phase30(mode30()).is_some(){1}else{forced_depth()}}
#[cfg(test)]mod b449_tests{use super::*;#[test]fn one_pending_guard(){for (mode,phase) in [(130,8000),(131,12000),(132,16000),(133,20000),(134,24000),(137,16000)]{assert_eq!(phase30(mode),Some(phase));assert_eq!(plan30(mode,32,1,33333,Some(33333),4000,true),Some((phase-4000,true)));assert_eq!(plan30(mode,32,1,33333,Some(33333),phase+500,true),Some((0,true)));assert_eq!(plan30(mode,31,1,33333,Some(33333),0,true),None);assert_eq!(plan30(mode,32,2,33333,Some(33333),0,true),None);assert_eq!(plan30(mode,32,1,16667,Some(16667),0,true),None);assert_eq!(plan30(mode,32,1,33333,Some(16667),0,true),None);assert_eq!(plan30(mode,32,1,33333,Some(33333),0,false),None);assert_eq!(queue_limit_for(4,33333,mode),4);}assert_eq!(phase30(103),None);assert_eq!(present_gate(136,30),0);assert_eq!(present_gate(137,30),0);assert_eq!(present_gate(137,60),10000);assert!(within_budget(33333,4000,0,20000,8500));assert!(!within_budget(33333,5000,0,20000,8500));}}
