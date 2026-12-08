//! B444: single fixed-reserve hybrid candidate, both transport policies.
pub const GROUPS:usize=2;
pub const TOTAL:usize=8;
pub fn count(group:usize)->usize{assert!(group<GROUPS);4}
pub fn group(i:usize)->(u64,bool){assert!(i<GROUPS);(4,i==1)}
pub fn ordinal(group:usize,local:usize)->usize{group*4+local}
#[derive(Clone,Copy,Debug)]
pub struct Case{pub name:&'static str,pub mode:u64,pub delay:u64,pub fps:u64,pub seconds:u64,pub burst:bool,pub loss:bool,pub bgr:bool}
pub fn cases(group:usize)->Vec<Case>{
 assert!(group<GROUPS);
 let c=|name,mode,fps,seconds,loss|Case{name,mode,delay:2000,fps,seconds,burst:true,loss,bgr:false};
 vec![c("legacy_loss60",17,60,60,true),c("prepared_loss60",21,60,60,true),c("legacy_loss30",17,30,60,true),c("prepared_loss30",21,30,60,true)]
}
pub fn mixed(mode:u64)->bool{mode==20}
pub fn frame_count(seconds:u64,fps:u64,mixed:bool)->u64{if mixed{4500}else{seconds*fps}}
// Continuous RTP clock, same encoded 60fps fixture across the cadence-only change.
// Do not reset the codec or claim an actual negotiated SPS/stream switch.
pub fn frame(i:u64,fps:u64,mixed:bool,burst:bool)->(u64,u64,u32){
 let (offset,j,f)=if !mixed{(0,i,fps)}else if i<1800{(0,i,60)}else if i<2700{(30,i-1800,30)}else{(60,i-2700,60)};
 let tick=offset*90000+(j+1)*(90000/f);
 (offset*1_000_000+arrival_us(j,f,burst),if f==60{16667}else{33333},tick as u32)
}
pub fn phase(enqueued_us:u64)->usize{if enqueued_us<30_000_000{0}else if enqueued_us<60_000_000{1}else{2}}
pub fn phase_pass(phase:usize,n:u64,mean:u64,p95:u64,p99:u64)->bool{
 let (expected,limit,p95lim,p99lim)=if phase==1{(600,50_000,90_000,150_000)}else{(1200,30_000,65_000,120_000)};
 n>=expected*99/100&&mean<limit&&p95<=p95lim&&p99<=p99lim
}
// Same ordered synthetic arrival model as B441; compare equivalent burst cycles.
pub fn arrival_us(i:u64,fps:u64,burst:bool)->u64{
 let t=i*1_000_000/fps;if !burst{return t;}
 let jitter=[0,1000,3500,0,6000,2000,0,4500,1000,0,2500,500][(i%12)as usize];
 let cycle=i%(fps*10);let base=t+jitter;
 if cycle>=fps*5&&cycle<fps*5+fps/8{base.max((i-cycle+fps*5)*1_000_000/fps+120_000)}else{base}
}
#[derive(Default)]pub struct Health{pub peak_depth:u32,pub max_bad_us:u64,pub over100:u64,pub bad_since:Option<u64>,pub last_reset:Option<u64>,pub resets:u64,pub recovered:u64,pub recovery_pending:bool}
impl Health{
 pub fn observe(&mut self,now:u64,age:u64,depth:u32){
  self.peak_depth=self.peak_depth.max(depth);
  if age>=100_000{self.over100+=1;}
  if depth>=4&&age>=100_000{let at=*self.bad_since.get_or_insert(now);self.max_bad_us=self.max_bad_us.max(now.saturating_sub(at));}
  else{self.bad_since=None;}
 }
 pub fn armed(&self,now:u64)->bool{!self.recovery_pending&&self.bad_since.is_some_and(|at|now.saturating_sub(at)>=500_000)&&self.last_reset.is_none_or(|at|now.saturating_sub(at)>=10_000_000)}
 pub fn reset(&mut self,now:u64){self.resets+=1;self.last_reset=Some(now);self.bad_since=None;self.recovery_pending=true;}
 pub fn confirm(&mut self,now:u64,enqueued:u64,depth:u32,age:u64){
  if self.recovery_pending&&self.last_reset.is_some_and(|at|enqueued>=at&&now>=at)&&depth<=2&&age<100_000{self.recovered+=1;self.recovery_pending=false;}
 }
}

pub fn latency_pass(fps:u64,mean:u64,p95:u64,p99:u64,coverage:u64,first:u64,last:u64,first_n:u64,last_n:u64,max_bad:u64,peak:u32,resets:u64)->bool{
 let (limit,p95lim,p99lim)=if fps==30{(50_000,90_000,150_000)}else{(30_000,65_000,120_000)};
 mean<limit&&p95<=p95lim&&p99<=p99lim&&coverage>=9900&&first_n>=fps*9&&last_n>=fps*9&&last<=first.saturating_add(5_000)&&max_bad<500_000&&peak<=4&&resets==0
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn matrix(){let c=(0..GROUPS).flat_map(cases).collect::<Vec<_>>();assert_eq!(c.len(),TOTAL);assert_eq!(c.iter().map(|x|x.seconds).sum::<u64>(),480);assert_eq!(group(0),(4,false));assert_eq!(group(1),(4,true));assert_eq!(ordinal(1,4),8);}
 #[test]fn cadence(){assert_eq!(frame_count(90,60,true),4500);assert_eq!(frame(1799,60,true,false),(29_983_333,16667,2_700_000));assert_eq!(frame(1800,60,true,false),(30_000_000,33333,2_703_000));assert_eq!(frame(2699,60,true,false),(59_966_666,33333,5_400_000));assert_eq!(frame(2700,60,true,false),(60_000_000,16667,5_401_500));assert_eq!(frame(4499,60,true,false).2,8_100_000);assert_eq!(phase(30_000_000),1);assert_eq!(phase(60_000_000),2);}
 #[test]fn criteria(){assert!(latency_pass(60,25000,50000,100000,9999,25000,26000,600,600,0,3,0));assert!(!latency_pass(60,199449,324999,343749,9971,40000,320000,600,600,1000000,20,0));assert!(latency_pass(30,40000,70000,100000,9999,40000,41000,300,300,0,3,0));assert!(!phase_pass(1,590,40000,70000,110000));assert!(phase_pass(1,599,40000,70000,110000));}
}

#[derive(Default)]pub struct RecoveryGate{pub waiting:bool,pub requests:u64,pub unexpected:u64,pub idr_not_ready:u64,pub accepted_idr:u64,pub overlaps:u64}
impl RecoveryGate{
 pub fn start(&mut self,unexpected:bool)->bool{if self.waiting{return false;}self.waiting=true;self.requests+=1;self.unexpected+=unexpected as u64;true}
 pub fn allows(&mut self,idr:bool,ready:bool)->bool{if !self.waiting{return true;}if !idr{return false;}if !ready{self.idr_not_ready+=1;return false;}true}
 pub fn accepted(&mut self,idr:bool){if self.waiting&&idr{self.waiting=false;self.accepted_idr+=1;}}
}
#[cfg(test)]mod recovery_tests{use super::*;#[test]fn single_request(){let mut g=RecoveryGate::default();assert!(g.start(false));assert!(!g.start(true));assert!(!g.allows(false,true));assert!(!g.allows(true,false));assert!(g.allows(true,true));g.accepted(true);assert!(!g.waiting);assert_eq!(g.requests,1);assert_eq!(g.accepted_idr,1);assert!(g.start(true));assert_eq!(g.unexpected,1);}}
