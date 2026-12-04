//! B423 standalone lab controls. No production branch changes.
use std::sync::atomic::{AtomicU64,Ordering::Relaxed};
static FEED:AtomicU64=AtomicU64::new(0);
static FAST_PULL:AtomicU64=AtomicU64::new(2000);
static SLOW_PULL:AtomicU64=AtomicU64::new(0);
static DEPTH_TWO:AtomicU64=AtomicU64::new(0);
pub static PULL_CALLS:AtomicU64=AtomicU64::new(0);
pub static PULL_PICTURES:AtomicU64=AtomicU64::new(0);
pub static PULL_ERRORS:AtomicU64=AtomicU64::new(0);
pub fn configure(feed:u64,fast:u64,slow:u64,depth_two:bool){
 FEED.store(feed,Relaxed);FAST_PULL.store(fast,Relaxed);SLOW_PULL.store(slow,Relaxed);DEPTH_TWO.store(depth_two as u64,Relaxed);
 for a in [&PULL_CALLS,&PULL_PICTURES,&PULL_ERRORS]{a.store(0,Relaxed);}
}
pub fn floor(base:u64,period:u64,seq:u64,percent:u64)->u64{
 if seq<16||percent==0||!matches!(period,16667|33333){base}else{base.min(period*percent.clamp(40,90)/100)}
}
pub fn feed_floor(base:u64,period:u64,seq:u64)->u64{floor(base,period,seq,FEED.load(Relaxed))}
pub fn choose(original:Option<(u64,bool)>,seq:u64,pending:usize,period:u64,raw:Option<u64>,fast:u64,slow:u64,depth_two:bool)->Option<(u64,bool)>{
 if seq<16{return original;}
 if period==16667{
   if let Some((_,false))=original{return Some((fast.min(2000),false));}
   if depth_two&&seq>=32&&pending==2&&raw.is_some_and(|x|(13000..=20000).contains(&x)){return Some((fast.min(2000),true));}
 }
 if period==33333&&slow!=0&&seq>=32&&pending==2&&raw.is_some_and(|x|(27000..=40000).contains(&x)){
   if let Some((_,true))=original{return Some((slow.clamp(12000,16000),true));}
 }
 original
}
pub fn pull_plan(original:Option<(u64,bool)>,seq:u64,pending:usize,period:u64,raw:Option<u64>)->Option<(u64,bool)>{
 choose(original,seq,pending,period,raw,FAST_PULL.load(Relaxed),SLOW_PULL.load(Relaxed),DEPTH_TWO.load(Relaxed)!=0)
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn baseline_and_warmup(){assert_eq!(floor(15000,16667,20,0),15000);assert_eq!(floor(16667,16667,10,40),16667);assert_eq!(floor(15000,16667,20,80),13333);}
 #[test]fn pull_guards(){assert_eq!(choose(None,20,2,16667,Some(16667),0,0,true),None);assert_eq!(choose(None,40,2,16667,Some(16667),1000,0,true),Some((1000,true)));assert_eq!(choose(None,40,2,16667,None,1000,0,true),None);assert_eq!(choose(Some((13000,true)),40,2,33333,Some(33333),2000,12000,false),Some((12000,true)));assert_eq!(choose(None,40,2,33333,Some(33333),2000,12000,false),None);}
}
