//! Standalone public AVCDEC color probe. Never uses SDL texture pointers.
use super::{decoder::PublicDecoder,memory::CdramBlock,DecoderConfig,VideoTextureTarget,au_normalize};
use crate::ultimate_lab::{fixture,stats::{Stats,target_us},config,abort,flush};
use anyhow::{Result,bail};
use std::{io::Write,time::{Duration,Instant},collections::{BTreeMap,BTreeSet}};
type Report=std::io::BufWriter<std::fs::File>;
const W:usize=960;const H:usize=544;
fn rgb(y:u8,u:u8,v:u8,matrix:u32)->[u8;3]{
 let y=y as i32;let u=u as i32-128;let v=v as i32-128;
 let (l,r,g1,g2,b)=match matrix{0=>(298*(y-16),409,100,208,516),1=>(298*(y-16),459,55,136,541),_=>(256*y,403,48,120,475)};
 let cv=|x:i32|((x+128)>>8).clamp(0,255)as u8;
 [cv(l+r*v),cv(l-g1*u-g2*v),cv(l+b*u)]
}
fn sample(data:&[u8],fmt:u32,x:usize,y:usize,matrix:u32)->[u8;3]{
 let i=y*W+x;
 match fmt{0=>{let v=u16::from_le_bytes([data[i*2],data[i*2+1]]);let a=(v&31)as u32;let g=((v>>5)&63)as u32;let b=((v>>11)&31)as u32;[(a*255/31)as u8,(g*255/63)as u8,(b*255/31)as u8]},
 1=>{let uv=W*H+(y/2)*W+(x&!1);rgb(data[i],data[uv],data[uv+1],matrix)},
 _=>[data[i*4],data[i*4+1],data[i*4+2]]}
}
fn snapshot(data:&[u8],fmt:u32,name:&str,r:&mut Report)->Result<()>{
 // CPU conversion only after the timed sweep. PNG represents scratch output,
 // not the physical OLED/LCD nor SDL's YUV conversion.
 let matrices:&[u32]=if fmt==1{&[0,1,2]}else{&[0]};
 for &matrix in matrices{
  let t=Instant::now();let mut out=Vec::with_capacity(W*H*3);
  for y in 0..H{for x in 0..W{out.extend_from_slice(&sample(data,fmt,x,y,matrix));}}
  let elapsed=t.elapsed().as_micros();
  let mut levels=BTreeSet::new();for x in 0..W{levels.insert(sample(data,fmt,x,H*3/4,matrix));}
  for i in 0..6{let x=(2*i+1)*W/12;writeln!(r,"PATCH matrix={matrix} index={i} rgb={:?}",sample(data,fmt,x,H/4,matrix))?;}
  writeln!(r,"RAMP matrix={matrix} unique_rgb={} offline_conversion_us={elapsed}",levels.len())?;
  let file=format!("{name}-matrix{matrix}.png");image::save_buffer(&file,&out,W as u32,H as u32,image::ColorType::Rgb8)?;
  writeln!(r,"PNG {file}")?;
  if fmt==1{
   // Quantize full-precision software RGB with and without Bayer4 before
   // conversion. This is an offline quality/cost candidate, not a GPU path.
   let bayer=[[0,8,2,10],[12,4,14,6],[3,11,1,9],[15,7,13,5]];
   for dith in [false,true]{
    let start=Instant::now();let mut reduced=Vec::with_capacity(out.len());
    for (i,px) in out.chunks_exact(3).enumerate(){let x=i%W;let y=i/W;let threshold=if dith{bayer[y%4][x%4]}else{8};
     for (j,&ch) in px.iter().enumerate(){let n=if j==1{63}else{31};let q=((ch as u32*n*16+threshold*255)/(255*16)).min(n);reduced.push((q*255/n)as u8);}
    }
    writeln!(r,"OFFLINE_565 dither={dith} conversion_us={}",start.elapsed().as_micros())?;
    image::save_buffer(format!("{name}-matrix{matrix}-dither{dith}.png"),&reduced,W as u32,H as u32,image::ColorType::Rgb8)?;
   }
  }
 }
 flush(r)
}
pub fn run(r:&mut Report,e:&mut sdl2::EventPump,fmt:u32,phy:bool,fps:u64,chart:Option<u32>,name:&str)->Result<()>{
 let bytes:&[u8]=match chart{Some(0)=>include_bytes!("../../../lab-fixtures/chart601.aupack"),Some(1)=>include_bytes!("../../../lab-fixtures/chart709.aupack"),Some(_)=>include_bytes!("../../../lab-fixtures/chartfull.aupack"),None if fps==60=>include_bytes!("../../../lab-fixtures/network60.aupack"),None=>include_bytes!("../../../lab-fixtures/network30.aupack")};
 let f=fixture::parse(bytes).map_err(anyhow::Error::msg)?;
 config::FORMAT.store(fmt,std::sync::atomic::Ordering::Relaxed);
 config::MEMORY.store(0,std::sync::atomic::Ordering::Relaxed);
 writeln!(r,"STAGE decoder_create")?;flush(r)?;
 let mut d=PublicDecoder::new(DecoderConfig{decode_width:f.w,decode_height:f.h,output_width:W as u32,output_height:H as u32})?;
 let pitch=if fmt==1{W}else if fmt==2{W*4}else{W*2};let len=if fmt==1{W*H*3/2}else{pitch*H};
 writeln!(r,"STAGE scratch_allocate requested={} phycont={phy}",len+4096)?;flush(r)?;
 let mem=if phy{CdramBlock::allocate_phycont("color_scratch",(len+4096)as u32)?}else{CdramBlock::allocate("color_scratch",(len+4096)as u32)?};
 if mem.ptr.is_null()||(mem.capacity() as usize)<len+4096{bail!("invalid scratch allocation");}
 unsafe{std::ptr::write_bytes(mem.ptr,0,len);std::ptr::write_bytes(mem.ptr.add(len),0xa5,4096);}
 let target=VideoTextureTarget{ptr:mem.ptr as usize,pitch:pitch as u32,capacity:len as u32};
 let n=if chart.is_some(){120}else{360};let start=Instant::now()+Duration::from_millis(50);
 let mut pending=BTreeMap::new();let mut seen=BTreeSet::new();let mut last=0;let mut calls=Stats::default();let mut age=Stats::default();let mut late=Stats::default();let mut no=0;
 writeln!(r,"STAGE first_decode fmt={fmt} pitch={pitch} capacity={} allocated={}",len,mem.capacity())?;flush(r)?;
 for i in 0..n{
  if abort(e){bail!("user aborted");}
  let due=start+Duration::from_micros(target_us(i,fps));if let Some(t)=due.checked_duration_since(Instant::now()){std::thread::sleep(t);}
  let at=Instant::now();late.add(at.saturating_duration_since(due).as_micros()as u64);
  let pts=(i as u64+1)*90000/fps;pending.insert(pts,at);
  let mut au=f.aus[i%120].to_vec();au_normalize::normalize(&mut au);
  let before=Instant::now();let pic=d.decode(&mut au,target,pts)?;let now=Instant::now();calls.add(now.duration_since(before).as_micros()as u64);
  if let Some(p)=pic{let Some(t)=pending.remove(&p)else{bail!("unknown output pts {p}");};if p<=last||!seen.insert(p){bail!("nonmonotonic output pts");}last=p;age.add(now.duration_since(t).as_micros()as u64);
   if seen.len()==1{writeln!(r,"STAGE first_picture color_metadata={:?}",d.lab_color_info)?;flush(r)?;}
  }else{no+=1;}
  if pending.len()>32{bail!("decoder retained more than 32 timestamps");}
 }
 let guard=unsafe{std::slice::from_raw_parts(mem.ptr.add(len),4096)};
 let intact=guard.iter().all(|&v|v==0xa5);
 writeln!(r,"RAW fmt={fmt} phycont={phy} fps={fps} chart={chart:?} submitted={n} verified={} pending={} empty={no} guard_intact={intact} color_metadata={:?}",seen.len(),pending.len(),d.lab_color_info)?;
 for (name,s) in [("decode_call",calls),("age",age),("schedule_late",late)]{writeln!(r,"DIST {name} {}",s.summary())?;}flush(r)?;
 if !intact||seen.is_empty(){bail!("scratch canary damaged or no pictures");}
 if chart.is_some(){let data=unsafe{std::slice::from_raw_parts(mem.ptr,len)};snapshot(data,fmt,name,r)?;}
 drop(d);drop(mem);Ok(())
}

pub(crate) fn with_decoder_memory<T>(r:&mut Report,phy:bool,job:impl FnOnce(&mut Report)->Result<T>)->Result<T>{
 config::FORMAT.store(0,std::sync::atomic::Ordering::Relaxed);
 config::MEMORY.store(if phy{2}else{1},std::sync::atomic::Ordering::Relaxed);
 writeln!(r,"STAGE DECODER_FIRST phycont={phy}")?;flush(r)?;
 let d=PublicDecoder::new(DecoderConfig{decode_width:1280,decode_height:720,output_width:960,output_height:544})?;
 writeln!(r,"STAGE DECODER_FIRST_READY")?;flush(r)?;
 let result=job(r);drop(d);result
}
