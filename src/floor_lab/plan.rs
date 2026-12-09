//! B447: measured candidate selection against B446 pace75.
pub const GROUPS:usize=1;
pub const TOTAL:usize=21;
pub const SCREEN:usize=9;
pub fn count(group:usize)->usize{assert!(group<GROUPS);TOTAL}
pub fn group(i:usize)->(u64,bool){assert!(i<GROUPS);(4,false)}
pub fn ordinal(group:usize,local:usize)->usize{group*TOTAL+local}
#[derive(Clone,Copy,Debug)]
pub struct Case{pub name:&'static str,pub mode:u64,pub delay:u64,pub fps:u64,pub seconds:u64,pub burst:bool,pub loss:bool,pub bgr:bool}
pub fn cases(group:usize)->Vec<Case>{
 assert!(group<GROUPS);
 let c=|name,mode,fps,seconds,loss|Case{name,mode,delay:2000,fps,seconds,burst:true,loss,bgr:false};
 vec![c("cloud_30_reference",103,30,60,false),c("pull_phase8",130,30,60,false),c("pull_phase12",131,30,60,false),c("pull_phase16",132,30,60,false),c("pull_phase20",133,30,60,false),c("pull_phase24",134,30,60,false),c("pace75_30",135,30,60,false),c("immediate_30",136,30,60,false),c("pull16_pace75_immediate",137,30,60,false),Case{burst:false,..c("smooth_30_reference",103,30,60,false)},Case{burst:false,..c("smooth_30_selected",103,30,60,false)},c("endurance_30_reference",103,30,180,false),c("endurance_30_selected",103,30,180,false),c("home_30_reference",103,30,60,false),c("home_30_selected",103,30,60,false),c("cloud_30_loss_reference",103,30,120,true),c("cloud_30_loss_selected",103,30,120,true),c("home_30_loss_reference",103,30,120,true),c("home_30_loss_selected",103,30,120,true),c("cloud_60_b448_guard",128,60,60,false),c("home_60_b448_guard",126,60,60,false)]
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
 #[test]fn matrix(){let c=(0..GROUPS).flat_map(cases).collect::<Vec<_>>();assert_eq!(c.len(),TOTAL);assert_eq!(c.iter().map(|x|x.seconds).sum::<u64>(),1740);assert_eq!(group(0),(4,false));assert_eq!(ordinal(0,21),21);}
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

 // Compare only valid cases. Require a meaningful gain with no substantial
 // tail regression. Selection is a lab decision, not a production feature.
 #[derive(Clone,Copy,Debug)]pub struct Rank{pub mode:u64,pub mean:u64,pub p95:u64,pub p99:u64,pub coverage:u64,pub eligible:bool}
 pub fn improves(base:Rank,c:Rank)->bool{base.eligible&&c.eligible&&c.mean.saturating_add(500)<=base.mean&&c.p95<=base.p95.saturating_add(2000)&&c.p99<=base.p99.saturating_add(5000)&&c.coverage.saturating_add(20)>=base.coverage}
 pub fn combine(base:Rank,others:&[Rank])->u64{
  let pace=others.iter().filter(|x|(101..=103).contains(&x.mode)&&improves(base,**x)).min_by_key(|x|(x.mean,x.p95,x.p99,x.mode)).map_or(0,|x|x.mode-100);
  let present=if others.iter().any(|x|x.mode==104&&improves(base,*x)){4}else{0};
  let reserve=if others.iter().any(|x|x.mode==108&&improves(base,*x)){8}else{0};
  100+pace+present+reserve
 }
 pub fn expected_losses(seconds:u64,warm:u64)->u64{(0..seconds).filter(|s|*s>=warm&&*s%10==5).count()as u64}
 #[cfg(test)]mod selection_tests{use super::*;#[test]fn excludes_unhealthy(){let b=Rank{mode:100,mean:25000,p95:40000,p99:90000,coverage:9999,eligible:true};let p=Rank{mode:101,mean:24000,..b};let p2=Rank{mode:102,mean:23500,p95:45000,..b};let early=Rank{mode:104,mean:24500,..b};let reserve=Rank{mode:108,mean:22000,eligible:false,..b};assert_eq!(combine(b,&[p,p2,early,reserve]),105);assert_eq!(combine(b,&[]),100);assert_eq!(expected_losses(120,10),11);assert_eq!(expected_losses(60,10),5);}}

// Only choose a directly measured candidate. Improvement in the mean or tail,
// never allow a material regression in the other metrics or coverage.
pub fn b447_improves(b:Rank,c:Rank)->bool{b.eligible&&c.eligible&&c.coverage.saturating_add(20)>=b.coverage&&c.mean<=b.mean.saturating_add(250)&&c.p95<=b.p95.saturating_add(1000)&&c.p99<=b.p99.saturating_add(2000)&&(c.mean.saturating_add(250)<=b.mean||c.p99.saturating_add(5000)<=b.p99||c.p95.saturating_add(2000)<=b.p95)}
pub fn select447(b:Rank,others:&[Rank])->u64{others.iter().filter(|c|b447_improves(b,**c)).min_by_key(|c|(c.p99,c.p95,c.mean,c.mode)).map_or(b.mode,|c|c.mode)}
pub fn endurance447(b:Rank,c:Rank)->bool{b.eligible&&c.eligible&&c.mean<=b.mean.saturating_add(500)&&c.p95<=b.p95.saturating_add(2000)&&c.p99<=b.p99.saturating_add(3000)&&c.coverage.saturating_add(20)>=b.coverage}
#[cfg(test)]mod b447_tests{use super::*;#[test]fn measured_only(){let b=Rank{mode:103,mean:23116,p95:27749,p99:87749,coverage:9996,eligible:true};let c=Rank{mode:116,mean:22500,..b};let bad=Rank{mode:118,p99:98000,mean:21000,..b};let tail=Rank{mode:120,p99:80000,..b};assert_eq!(select447(b,&[c,bad,tail]),120);assert_eq!(select447(b,&[bad]),103);assert!(!endurance447(b,bad));assert!(endurance447(b,c));assert_eq!(expected_losses(120,10),11);}}

// B448 compares matched scenarios; diagnostics are never ranked as candidates.
pub fn delay448(mode:u64)->u64{match mode{127=>0,128=>1000,_=>2000}}
pub fn no_regression448(b:Rank,c:Rank)->bool{b.eligible&&c.eligible&&c.mean<=b.mean.saturating_add(250)&&c.p95<=b.p95.saturating_add(1000)&&c.p99<=b.p99.saturating_add(2000)&&c.coverage.saturating_add(10)>=b.coverage}
pub fn loss_compare448(b:Rank,c:Rank,b_recovery:u64,c_recovery:u64,b_gap:u64,c_gap:u64)->bool{no_regression448(b,c)&&b_recovery>0&&c_recovery>0&&c_recovery<=b_recovery.saturating_add(20_000)&&c_gap<=b_gap.saturating_add(20_000)}
#[cfg(test)]mod b448_tests{use super::*;#[test]fn release_gates(){let b=Rank{mode:103,mean:21479,p95:27249,p99:27999,coverage:9481,eligible:true};let bad=Rank{mode:118,mean:21931,p99:39249,..b};assert!(!loss_compare448(b,bad,406000,406000,538000,538000));assert!(loss_compare448(b,b,406000,406000,538000,538000));assert!(!loss_compare448(b,b,406000,440000,538000,538000));assert_eq!(delay448(127),0);assert_eq!(delay448(128),1000);assert_eq!(delay448(103),2000);assert_eq!(cases(0).len(),TOTAL);}}

// B449: minimum meaningful improvement of 1ms mean or 5ms P99, no
// worsening tails/coverage beyond the repeatability allowance.
pub fn improves449(b:Rank,c:Rank)->bool{no_regression448(b,c)&&(c.mean.saturating_add(1000)<=b.mean||c.p99.saturating_add(5000)<=b.p99||c.p95.saturating_add(2000)<=b.p95)}
pub fn select449(b:Rank,cs:&[Rank])->u64{cs.iter().filter(|c|improves449(b,**c)).min_by_key(|c|(c.mean,c.p95,c.p99,c.mode)).map_or(b.mode,|c|c.mode)}
pub fn guard60(c:Rank,home:bool)->bool{c.eligible&&c.coverage>=9980&&c.mean<=if home{23390}else{23382}&&c.p95<=29499&&c.p99<=if home{90000}else{85999}}
#[cfg(test)]mod b449_tests{use super::*;#[test]fn measured_candidates(){let b=Rank{mode:103,mean:40644,p95:58249,p99:94749,coverage:9993,eligible:true};let c=Rank{mode:132,mean:29000,p95:40000,p99:90000,..b};let bad=Rank{mode:133,mean:23000,p99:100000,..b};assert_eq!(select449(b,&[c,bad]),132);assert_eq!(select449(b,&[bad]),103);assert!(!improves449(b,Rank{mean:40300,..b}));assert!(guard60(Rank{mode:128,mean:22882,p95:27499,p99:82999,coverage:9996,eligible:true},false));assert!(!guard60(b,false));}}

// Quick: same nine screening candidates + smooth reference and selected.
// 25s gives 5s warmup and two independent 10s measurement windows.
pub const QUICK_TOTAL:usize=11;
pub fn quick_cases(group:usize)->Vec<Case>{cases(group).into_iter().take(QUICK_TOTAL).map(|c|Case{seconds:25,..c}).collect()}
#[cfg(test)]mod quick_tests{use super::*;#[test]fn quick_matrix(){let c=quick_cases(0);assert_eq!(c.len(),QUICK_TOTAL);assert_eq!(c.iter().map(|x|x.seconds).sum::<u64>(),275);assert!(c.iter().all(|x|x.fps==30&&!x.loss));assert!(c[..SCREEN].iter().all(|x|x.burst));assert!(!c[9].burst&&!c[10].burst);}}
