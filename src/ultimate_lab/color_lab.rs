//! B420: separate resumable offline color/texture lab.
use super::*;
use std::sync::atomic::Ordering::Relaxed;
use crate::streaming::video::color_raw;
const OUT:&str="ux0:data/green-vita-color-lab";
fn mem(r:&mut Report)->Result<()>{
 unsafe{let mut m:vitasdk_sys::SceKernelFreeMemorySizeInfo=std::mem::zeroed();m.size=std::mem::size_of_val(&m)as i32;let rc=vitasdk_sys::sceKernelGetFreeMemorySize(&mut m);writeln!(r,"MEMORY rc={rc} user={} cdram={} phycont={}",m.size_user,m.size_cdram,m.size_phycont)?;}flush(r)
}
fn marker(path:&Path,value:&str)->Result<()>{
 let mut f=OpenOptions::new().create_new(true).write(true).open(path)?;f.write_all(value.as_bytes())?;f.sync_all()?;Ok(())
}
fn retire(c:&mut Canvas<Window>)->Result<()>{c.set_draw_color(Color::BLACK);c.clear();c.present();blank()?;blank()?;blank()?;Ok(())}
fn pixel(fmt:u32)->PixelFormatEnum{match fmt{0=>PixelFormatEnum::BGR565,1=>PixelFormatEnum::NV12,_=>PixelFormatEnum::ABGR8888}}
fn set_matrix(matrix:u32){use sdl2::sys::SDL_YUV_CONVERSION_MODE::*;unsafe{sdl2::sys::SDL_SetYUVConversionMode(match matrix{0=>SDL_YUV_CONVERSION_BT601,1=>SDL_YUV_CONVERSION_BT709,_=>SDL_YUV_CONVERSION_JPEG});}}
fn allocate(c:&mut Canvas<Window>,r:&mut Report,fmt:u32,count:usize,matrix:u32)->Result<Vec<Texture>>{
 let format=pixel(fmt);if fmt!=0&&!c.info().texture_formats.contains(&format){bail!("format not advertised: {format:?}");}
 set_matrix(matrix);let mut v=Vec::new();
 let result=(||->Result<()>{
 for i in 0..count{
  writeln!(r,"STAGE SDL_CREATE fmt={format:?} index={i} size={W}x{H}")?;mem(r)?;
  let mut t=c.create_texture_streaming(format,W,H).map_err(anyhow::Error::msg)?;
  writeln!(r,"STAGE SDL_QUERY index={i}")?;flush(r)?;
  if t.query().format!=format{unsafe{t.destroy();}bail!("SDL substituted format");}
  if fmt==1{let luma=(W*H)as usize;let mut neutral=vec![128u8;luma*3/2];neutral[..luma].fill(if matrix==2{0}else{16});writeln!(r,"STAGE SDL_NV12_UPDATE index={i}")?;flush(r)?;if let Err(e)=t.update(None,&neutral,W as usize){unsafe{t.destroy();}bail!("NV12 update: {e}");}}
  writeln!(r,"STAGE SDL_LOCK index={i}")?;flush(r)?;
  let layout=t.with_lock(None,|pixels,pitch|{
   let bpp=if fmt==2{4}else{2};let need=if fmt==1{pitch*H as usize*3/2}else{pitch*H as usize};
   let valid=if fmt==1{pitch==W as usize&&pixels.len()>=need}else{pitch>=W as usize*bpp&&pitch%bpp==0&&pixels.len()>=need};
   (valid,pitch,pixels.len(),pixels.as_ptr()as usize%64)
  });
  match layout{Ok((true,pitch,len,align))=>{writeln!(r,"SDL_LAYOUT index={i} pitch={pitch} bytes={len} pointer_mod64={align}")?;flush(r)?;v.push(t);},Ok(other)=>{writeln!(r,"SDL_BAD_LAYOUT {other:?}")?;flush(r)?;unsafe{t.destroy();}bail!("invalid layout");},Err(err)=>{unsafe{t.destroy();}bail!("SDL lock: {err}");}}
 }
 Ok(())})();
 if let Err(e)=result{writeln!(r,"STAGE SDL_CLEANUP count={}",v.len())?;flush(r)?;for t in v{unsafe{t.destroy();}}return Err(e);}
 Ok(v)
}
fn sdl_case(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report,fmt:u32,count:usize,matrix:u32,fps:Option<u64>)->Result<()>{
 retire(c)?;config::FORMAT.store(fmt,Relaxed);config::MEMORY.store(0,Relaxed);
 let mut ts=allocate(c,r,fmt,count,matrix)?;
 let result=if let Some(fps)=fps{writeln!(r,"STAGE DIRECT_REPLAY fmt={fmt} fps={fps}")?;flush(r)?;replay(c,&mut ts,e,r,60+fmt as i32,fps,false)}else{Ok(())};
 writeln!(r,"STAGE RETIRE_TEXTURES")?;flush(r)?;retire(c)?;
 for (i,t) in ts.into_iter().enumerate(){writeln!(r,"STAGE SDL_DESTROY index={i}")?;flush(r)?;unsafe{t.destroy();}}
 config::FORMAT.store(0,Relaxed);mem(r)?;result
}
fn visual_chart(c:&mut Canvas<Window>,e:&mut sdl2::EventPump,r:&mut Report,fmt:u32,matrix:u32)->Result<()>{
 retire(c)?;
 let mut ts=allocate(c,r,fmt,1,matrix)?;
 let result=(||->Result<()>{
 let t=&mut ts[0];
 let patches=[(16u8,128u8,128u8),(235,128,128),(81,90,240),(145,54,34),(41,240,110),(128,128,128)];
 let w=W as usize;let h=H as usize;
 writeln!(r,"STAGE CHART_UPLOAD fmt={fmt} matrix={matrix}")?;flush(r)?;
 if fmt==1{
   let mut data=vec![128u8;w*h*3/2];
   for y in 0..h{for x in 0..w{data[y*w+x]=if y<h/2{patches[x*6/w].0}else{16+(219*x/(w-1))as u8};}}
   for y in 0..h/2{for x in (0..w).step_by(2){let(_,u,v)=if y<h/4{patches[x*6/w]}else{(128,128,128)};let i=w*h+y*w+x;data[i]=u;data[i+1]=v;}}
   t.update(None,&data,w).map_err(anyhow::Error::msg)?;
 }else{
   let colors=[[0u8,0,0],[255,255,255],[255,0,0],[0,255,0],[0,0,255],[128,128,128]];
   t.with_lock(None,|data,pitch|{for y in 0..h{for x in 0..w{
     let [red,green,blue]=if y<h/2{colors[x*6/w]}else{let a=(255*x/(w-1))as u8;[a,a,a]};
     if fmt==2{let i=y*pitch+x*4;data[i..i+4].copy_from_slice(&[red,green,blue,255]);}
     else{let i=y*pitch+x*2;let v=((blue as u16>>3)<<11)|((green as u16>>2)<<5)|(red as u16>>3);data[i..i+2].copy_from_slice(&v.to_le_bytes());}
   }}}).map_err(anyhow::Error::msg)?;
 }
 writeln!(r,"STAGE CHART_PRESENT")?;flush(r)?;
 c.clear();c.copy(t,None,None).map_err(anyhow::Error::msg)?;
 // A broken Vita SDL readback can be all zeros. Log it as inconclusive;
 // do not use it to claim actual displayed colors.
 match c.read_pixels(None,PixelFormatEnum::RGB24){Ok(data) if data.len()==w*h*3=>{
  let zeros=data.iter().all(|&v|v==0);writeln!(r,"READBACK all_zero={zeros} scope=SDL_not_physical")?;
  for i in 0..6{let at=(h/4*w+(i*2+1)*w/12)*3;writeln!(r,"READBACK_PATCH {i} rgb={:?}",&data[at..at+3])?;}
 },Ok(data)=>writeln!(r,"READBACK unexpected_bytes={}",data.len())?,Err(err)=>writeln!(r,"READBACK unavailable {err}")?}
 c.present();flush(r)?;
 let until=Instant::now()+Duration::from_secs(5);while Instant::now()<until{if abort(e){bail!("user aborted");}std::thread::sleep(Duration::from_millis(50));}
 Ok(())})();
 retire(c)?;for t in ts{unsafe{t.destroy();}}result
}
#[derive(Clone,Copy)]enum Case{Raw(u32,bool,u64,Option<u32>),Alloc(u32,usize),DecoderFirst(u32,bool),Chart(u32,u32),Replay(u32,u32,u64)}
fn label(c:Case)->String{match c{Case::Raw(f,p,fps,chart)=>format!("raw fmt={f} phycont={p} fps={fps} chart={chart:?}"),Case::Alloc(f,n)=>format!("SDL allocate fmt={f} count={n}"),Case::DecoderFirst(f,p)=>format!("decoder first fmt={f} phycont={p} count=3"),Case::Chart(f,m)=>format!("display chart fmt={f} matrix={m}"),Case::Replay(f,m,fps)=>format!("direct replay fmt={f} matrix={m} fps={fps}")}}
pub fn run()->Result<()>{
 std::fs::create_dir_all(OUT)?;
 let mut r=BufWriter::new(OpenOptions::new().create(true).append(true).open(Path::new(OUT).join("b420-report.txt"))?);
 writeln!(r,"\nOPEN B420 COLOR LAB formats=0:BGR565,1:NV12,2:RGBA8888 matrix=0:601limited,1:709limited,2:709full software / SDL JPEG separate")?;mem(&mut r)?;
 let sdl=sdl2::init().map_err(anyhow::Error::msg)?;let video=sdl.video().map_err(anyhow::Error::msg)?;let _=crate::input::register_vita_controller_mapping(&sdl);let gc=sdl.game_controller().map_err(anyhow::Error::msg)?;let _controller=crate::input::open_first_controller(&gc);
 unsafe{sdl2::sys::SDL_DisableScreenSaver();}
 let mut e=sdl.event_pump().map_err(anyhow::Error::msg)?;
 let mut c=video.window("GreenVita Color Lab",W,H).position_centered().build()?.into_canvas().accelerated().build()?;
 c.set_logical_size(W,H).map_err(anyhow::Error::msg)?;
 let ctx=egui::Context::default();let mut painter=SdlEguiPainter::default();
 writeln!(r,"RENDERER {} formats={:?} flags={:#x}",c.info().name,c.info().texture_formats,c.info().flags)?;flush(&mut r)?;
 let mut cases=Vec::new();
 // Baseline first, then raw scratch in both memory regions, charts and timing.
 for fmt in [0,2,1]{for phy in [true,false]{for fps in [60,30]{cases.push(Case::Raw(fmt,phy,fps,None));}for chart in 0..3{cases.push(Case::Raw(fmt,phy,60,Some(chart)));}}}
 for fmt in [0,2,1]{for count in [1,3]{cases.push(Case::Alloc(fmt,count));}}
 for fmt in [0,2,1]{for phy in [false,true]{cases.push(Case::DecoderFirst(fmt,phy));}}
 for fmt in [0,2,1]{for matrix in 0..(if fmt==1{3}else{1}){cases.push(Case::Chart(fmt,matrix));}}
 for fmt in [0,2,1]{for matrix in 0..(if fmt==1{3}else{1}){for fps in [60,30]{cases.push(Case::Replay(fmt,matrix,fps));}}}
 let n=cases.len();let(mut passed,mut failed,mut interrupted)=(0,0,0);
 for (i,case) in cases.into_iter().enumerate(){
  let start=Path::new(OUT).join(format!("case-{i:02}.started"));let end=Path::new(OUT).join(format!("case-{i:02}.done"));
  if end.exists(){let s=std::fs::read_to_string(&end).unwrap_or_default();if s=="completed"{passed+=1;}else{failed+=1;}continue;}
  if start.exists(){writeln!(r,"CASE_INTERRUPTED {i} {} previous run stopped before CASE_END; skip",label(case))?;flush(&mut r)?;interrupted+=1;continue;}
  screen(&mut c,&ctx,&mut painter,"COLOR LAB B420",&format!("{}/{} — {}\nReport: {OUT}",i+1,n,label(case)),i as f32/n as f32)?;
  if abort(&mut e){break;}
  writeln!(r,"CASE_BEGIN {i} {}",label(case))?;mem(&mut r)?;marker(&start,&label(case))?;
  let result=match case{Case::Raw(f,p,fps,chart)=>color_raw::run(&mut r,&mut e,f,p,fps,chart,&format!("{OUT}/case-{i:02}")),Case::Alloc(f,count)=>sdl_case(&mut c,&mut e,&mut r,f,count,0,None),Case::DecoderFirst(f,phy)=>color_raw::with_decoder_memory(&mut r,phy,|r|sdl_case(&mut c,&mut e,r,f,3,0,None)),Case::Chart(f,m)=>visual_chart(&mut c,&mut e,&mut r,f,m),Case::Replay(f,m,fps)=>sdl_case(&mut c,&mut e,&mut r,f,3,m,Some(fps))};
  config::FORMAT.store(0,Relaxed);config::MEMORY.store(0,Relaxed);
  let status=match result{Ok(())=>{passed+=1;"completed"},Err(ref err) if err.to_string()=="user aborted"=>{writeln!(r,"CASE_ABORTED {i}")?;flush(&mut r)?;interrupted+=1;break;},Err(err)=>{writeln!(r,"CASE_ERROR {i} {err:#}")?;failed+=1;"failed"}};
  writeln!(r,"CASE_END {i} status={status}")?;mem(&mut r)?;marker(&end,status)?;
 }
 writeln!(r,"SUMMARY total={n} completed={passed} failed={failed} interrupted={interrupted} not_run={} scope=offline; PNG scratch only; replay AU_to_present_return not photon; no live streaming; no forced hardware CSC values",n.saturating_sub(passed+failed+interrupted))?;flush(&mut r)?;
 screen(&mut c,&ctx,&mut painter,"COLOR LAB / results saved",&format!("Completed {passed} / {n}, failed {failed}, interrupted {interrupted}\n{OUT}/b420-report.txt\nSend report and PNG examples. Circle: exit."),1.)?;
 loop{if abort(&mut e){break;}std::thread::sleep(Duration::from_millis(50));}
 Ok(())
}
