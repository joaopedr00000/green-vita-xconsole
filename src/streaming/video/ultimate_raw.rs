//! Direct public AVCDEC scratch-output sweeps; not live presentation.
use super::{decoder::PublicDecoder,memory::CdramBlock,DecoderConfig,VideoTextureTarget,au_normalize};
use crate::ultimate_lab::{stats::{Stats,target_us},fixture,abort,flush};
use anyhow::{Result,bail};
use std::{collections::{BTreeMap,BTreeSet},io::Write,time::{Duration,Instant}};
fn wait(t:Instant){if let Some(d)=t.checked_duration_since(Instant::now()){std::thread::sleep(d);}}
fn us(d:Duration)->u64{d.as_micros() as u64}
#[derive(Clone,Copy)]pub struct Sweep{pub delay:u64,pub floor:usize,pub max:u8,pub predictive:bool,pub quality:bool}
fn hash(ptr:*const u8,len:usize)->u64{let bytes=unsafe{std::slice::from_raw_parts(ptr,len)};let digest=ring::digest::digest(&ring::digest::SHA256,bytes);u64::from_le_bytes(digest.as_ref()[..8].try_into().unwrap())}
pub fn run(r:&mut std::io::BufWriter<std::fs::File>,e:&mut sdl2::EventPump,fps:u64,case:Sweep,reference:&mut BTreeMap<u64,u64>)->Result<()>{
 let bytes:&[u8]=if fps==60{include_bytes!("../../../lab-fixtures/single.aupack")}else{include_bytes!("../../../lab-fixtures/vui30.aupack")};
 let f=fixture::parse(bytes).map_err(anyhow::Error::msg)?;let w=960;let h=544;
 let mem=CdramBlock::allocate("ultimate_raw",w*h*2)?;
 // Initialize the full visible buffer before any quality reads; no uninitialized padding.
 if case.quality{unsafe{std::ptr::write_bytes(mem.ptr,0,(w*h*2)as usize);}}
 let target=VideoTextureTarget{ptr:mem.ptr as usize,pitch:w*2,capacity:mem.capacity()};
 let mut d=PublicDecoder::new(DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:w,output_height:h})?;
 let count=if case.quality{120}else{360};
 let start=Instant::now()+Duration::from_millis(50);let mut pending=BTreeMap::<u64,Instant>::new();let mut seen=BTreeSet::new();let mut last=0;
 let mut ages=Stats::default();let mut calls=Stats::default();let mut pulls=Stats::default();let mut late=Stats::default();
 let mut pull_pictures=0;let mut empty=0;let mut mismatches=0;let mut checked=0;let mut unknown_hash=0;let mut bad=0;let mut completed=0;let mut cooldown=0u32;
 let mut best_delay=case.delay;let mut adaptive_good=[0u64;3];let mut adaptive_n=[0u64;3];let mut adaptive_sum=[0u64;3];let arms=[12_500,13_500,15_500];
 for i in 0..count{
 if abort(e){bail!("user aborted");}
 let due=start+Duration::from_micros(target_us(i,fps));wait(due);let at=Instant::now();late.add(us(at.saturating_duration_since(due)));
 let pts=(i as u64+1)*90_000/fps;pending.insert(pts,at);
 let mut au=f.aus[i%f.aus.len()].to_vec();au_normalize::normalize(&mut au);
 let a=Instant::now();let pic=d.decode(&mut au,target,pts)?;let done=Instant::now();calls.add(us(done-a));
 let mut record=|pic:u64,when:Instant,pending:&mut BTreeMap<u64,Instant>|->Option<u64>{
  let Some(orig)=pending.remove(&pic)else{bad+=1;return None;};
  if pic<=last||!seen.insert(pic){bad+=1;return None;}last=pic;
  let age=us(when.saturating_duration_since(orig));ages.add(age);
  if case.quality{
   let value=hash(mem.ptr,(w*h*2)as usize);
   if case.max==0{reference.insert(pic,value);}else if let Some(&ref_value)=reference.get(&pic){checked+=1;if ref_value!=value{mismatches+=1;}}else{unknown_hash+=1;}
  }
  Some(age)
 };
 if let Some(pic)=pic{record(pic,done,&mut pending);}
 completed+=1;if pending.len()>32{bail!("unbounded decoder retention");}
 if i<32||case.max==0||cooldown>0{cooldown=cooldown.saturating_sub(1);continue;}
 if case.predictive{let arm=if i%16==0||adaptive_n.contains(&0){(0..3).min_by_key(|&j|adaptive_n[j]).unwrap()}else{(0..3).max_by_key(|&j|(adaptive_good[j]*100_000/(adaptive_n[j]+1)).saturating_sub(adaptive_sum[j]/(adaptive_good[j]+1)/100)).unwrap()};best_delay=arms[arm];}
 let next=start+Duration::from_micros(target_us(i+1,fps));
 let earliest=done+Duration::from_micros(best_delay);if pending.len()<=case.floor||next.saturating_duration_since(earliest)<Duration::from_micros(8500){continue;}wait(earliest);
 for _ in 0..case.max{
 if pending.len()<=case.floor||next.saturating_duration_since(Instant::now())<Duration::from_micros(8500){break;}
 let a=Instant::now();let got=d.pull_picture(target,pts)?;let done=Instant::now();let elapsed=us(done-a);pulls.add(elapsed);
 let matched=if let Some(pic)=got{pull_pictures+=1;record(pic,done,&mut pending)}else{empty+=1;None};
 if case.predictive{if let Some(j)=arms.iter().position(|&x|x==best_delay){adaptive_n[j]+=1;if let Some(age)=matched{adaptive_good[j]+=1;adaptive_sum[j]+=age;}}}
 if elapsed>8500{cooldown=64;break;}if matched.is_none(){cooldown=8;break;}
 }
 if pending.len()>32{bail!("unbounded decoder retention");}
 }
 writeln!(r,"RAW fps={fps} delay_us={} floor={} max_pulls={} predictive={} quality={} submitted={completed} matched={} pending={} bad_pts={bad} pull_calls={} pull_pictures={pull_pictures} empty={empty} hashes_checked={checked} hash_mismatch={mismatches} hash_unknown={unknown_hash} scope=direct_public_AVCDEC_no_display",case.delay,case.floor,case.max,case.predictive,case.quality,seen.len(),pending.len(),pulls.values.len())?;
 for (name,s) in [("age",ages),("decode_call",calls),("pull_call",pulls),("schedule_late",late)]{writeln!(r,"DIST {name} {}",s.summary())?;}
 flush(r)
}
