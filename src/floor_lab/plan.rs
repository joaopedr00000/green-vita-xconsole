//! B442: deterministic ten-minute Remote Play recovery comparison.
pub const GROUPS:usize=2;
pub const TOTAL:usize=6;
pub fn count(group:usize)->usize{[2,4][group]}
pub fn group(i:usize)->(u64,bool){assert!(i<GROUPS);(4+i as u64,true)}
pub fn ordinal(group:usize,local:usize)->usize{if group==0{local}else{2+local}}
#[derive(Clone,Copy,Debug)]
pub struct Case{pub name:&'static str,pub mode:u64,pub delay:u64,pub fps:u64,pub seconds:u64,pub burst:bool,pub loss:bool,pub bgr:bool}
pub fn cases(group:usize)->Vec<Case>{
 let c=|name,mode,delay,seconds|Case{name,mode,delay,fps:60,seconds,burst:true,loss:false,bgr:false};
 match group{0=>vec![c("home_baseline",9,2000,60),c("hybrid_fixed",17,2000,90)],
 1=>vec![c("hybrid_lowdelay",17,2000,90),c("hybrid_adaptive_budget",18,2000,90),c("hybrid_watchdog",19,2000,90),c("hybrid_watchdog_endurance",19,2000,180)],_=>panic!("invalid group")}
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
pub fn latency_pass(mean:u64,p95:u64,p99:u64,coverage:u64,first:u64,last:u64,first_n:u64,last_n:u64,max_bad:u64,peak:u32,resets:u64)->bool{
 mean<30_000&&p95<=65_000&&p99<=120_000&&coverage>=9900&&first_n>=500&&last_n>=500&&last<=first.saturating_add(5_000)&&max_bad<500_000&&peak<=4&&resets==0
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn matrix(){let c=(0..GROUPS).flat_map(cases).collect::<Vec<_>>();assert_eq!(c.len(),TOTAL);assert_eq!(c.iter().map(|x|x.seconds).sum::<u64>(),600);assert_eq!(count(0),2);assert_eq!(count(1),4);assert!(c.iter().all(|x|x.fps==60&&x.burst&&!x.bgr&&!x.loss));assert_eq!(ordinal(1,4),6);}
 #[test]fn watchdog(){let mut h=Health::default();h.observe(0,100000,4);h.observe(499999,110000,4);assert!(!h.armed(499999));h.observe(500000,120000,5);assert!(h.armed(500000));h.reset(500000);assert!(!h.armed(600000));h.confirm(600000,499999,1,20000);assert_eq!(h.recovered,0);h.confirm(600000,500001,1,20000);assert_eq!(h.recovered,1);h.observe(800000,110000,4);h.observe(1400000,110000,4);assert!(!h.armed(1400000));h.observe(1500000,20000,1);assert!(!h.armed(12000000));}
 #[test]fn reject_drift_and_resets(){assert!(latency_pass(25000,50000,100000,9999,25000,26000,600,600,0,3,0));assert!(!latency_pass(25000,50000,100000,9999,22000,32000,600,600,0,3,0));assert!(!latency_pass(199449,324999,343749,9971,40000,320000,600,600,1000000,20,0));assert!(!latency_pass(25000,50000,100000,9999,25000,26000,600,600,0,3,1));}
}
