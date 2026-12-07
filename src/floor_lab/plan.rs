//! B441 deterministic plan; host-tested, no Vita dependencies.
pub const GROUPS:usize=4;
pub const CASES:usize=48;
pub const TOTAL:usize=GROUPS*CASES;
pub const SHORT:u64=26;
pub const LONG:u64=180;
pub fn group(i:usize)->(u64,bool){assert!(i<GROUPS);(4+(i/2)as u64,i%2==1)}
#[derive(Clone,Copy,Debug)]
pub struct Case{pub name:&'static str,pub mode:u64,pub delay:u64,pub fps:u64,pub seconds:u64,pub burst:bool,pub loss:bool,pub bgr:bool}
pub fn cases()->Vec<Case>{
 let mut v=Vec::with_capacity(CASES);
 let mut add=|name,mode,delay,fps,seconds,burst,loss,bgr|v.push(Case{name,mode,delay,fps,seconds,burst,loss,bgr});
 for fps in [60,30]{let base=if fps==60{9}else{7};add("baseline",base,2000,fps,SHORT,false,false,false);add("no_pull",1,0,fps,SHORT,false,false,false);add("bgr_control",base,2000,fps,SHORT,false,false,true);}
 for fps in [60,30]{for (name,mode) in [("depth1_fixed",14),("depth2_fixed",15)]{for delay in [0,1000,2000,4000,6000,8000]{add(name,mode,delay,fps,SHORT,false,false,false);}}}
 for fps in [60,30]{let base=if fps==60{9}else{7};add("burst_baseline",base,2000,fps,SHORT,true,false,false);for delay in if fps==60{[0,2000]}else{[2000,8000]}{add("burst_depth2",15,delay,fps,SHORT,true,false,false);}add("burst_pace45",5,2000,fps,SHORT,true,false,false);add("burst_pace75",6,2000,fps,SHORT,true,false,false);add("early_present",13,2000,fps,SHORT,false,false,false);add("loss_baseline",base,2000,fps,SHORT,false,true,false);}
 add("adaptive_depth2",16,2000,60,SHORT,false,false,false);
 add("burst_adaptive_depth2",16,2000,60,SHORT,true,false,false);
 add("endurance_baseline",9,2000,60,LONG,true,false,false);
 add("endurance_adaptive_depth2",16,2000,60,LONG,true,false,false);
 assert_eq!(v.len(),CASES);v
}
pub fn arrival_us(i:u64,fps:u64,burst:bool)->u64{
 let t=i*1_000_000/fps;if !burst{return t;}
 let jitter=[0,1000,3500,0,6000,2000,0,4500,1000,0,2500,500][(i%12)as usize];
 let cycle=i%(fps*10);let base=t+jitter;
 if cycle>=fps*5&&cycle<fps*5+fps/8{base.max((i-cycle+fps*5)*1_000_000/fps+120_000)}else{base}
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn matrix(){let c=cases();assert_eq!(c.len(),48);assert_eq!(c.iter().map(|x|x.seconds).sum::<u64>(),46*26+360);assert_eq!(c.iter().filter(|x|x.bgr).count(),2);for fps in [60,30]{for mode in [14,15]{for delay in [0,1000,2000,4000,6000,8000]{assert_eq!(c.iter().filter(|x|x.fps==fps&&x.mode==mode&&x.delay==delay&&!x.burst).count(),1);}}}assert_eq!((0..GROUPS).map(group).collect::<Vec<_>>(),vec![(4,false),(4,true),(5,false),(5,true)]);}
 #[test]fn replay(){assert_eq!(arrival_us(60,60,false),1_000_000);assert_eq!(arrival_us(300,60,true),5_120_000);assert!(arrival_us(1,60,true)>arrival_us(1,60,false));}
}
