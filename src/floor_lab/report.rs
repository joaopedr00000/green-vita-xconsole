//! B425: bounded, nonblocking producer. Disk writes and fsync on a separate thread.
use std::{fs::File,io::{self,BufWriter,Write},sync::{Arc,mpsc::{sync_channel,SyncSender,TrySendError},atomic::{AtomicU64,Ordering::Relaxed}},thread::{self,JoinHandle},time::Instant};
#[derive(Default)]struct Stats{last:AtomicU64,max:AtomicU64,completed:AtomicU64}
pub struct Report{tx:Option<SyncSender<Vec<u8>>>,join:Option<JoinHandle<io::Result<()>>>,buf:Vec<u8>,stats:Arc<Stats>}
impl Report{
 pub fn new(file:File)->io::Result<Self>{
  let (tx,rx)=sync_channel::<Vec<u8>>(64);
  let stats=Arc::new(Stats::default());let s=stats.clone();
  let join=thread::Builder::new().name("b425-report-writer".into()).spawn(move||{
   let mut w=BufWriter::new(file);
   for batch in rx{let start=Instant::now();w.write_all(&batch)?;w.flush()?;w.get_ref().sync_all()?;let elapsed=start.elapsed().as_micros()as u64;s.last.store(elapsed,Relaxed);s.max.fetch_max(elapsed,Relaxed);s.completed.fetch_add(1,Relaxed);}
   Ok(())
  })?;
  Ok(Self{tx:Some(tx),join:Some(join),buf:Vec::with_capacity(4096),stats})
 }
 pub fn stats(&self)->(u64,u64,u64){(self.stats.last.load(Relaxed),self.stats.max.load(Relaxed),self.stats.completed.load(Relaxed))}
 pub fn finish(&mut self)->io::Result<()>{
  // Only called outside the timed run, after the decoder has retired.
  if !self.buf.is_empty(){self.tx.as_ref().ok_or_else(||io::Error::other("report closed"))?.send(std::mem::take(&mut self.buf)).map_err(|_|io::Error::other("report writer disconnected"))?;}
  self.tx.take();
  if let Some(j)=self.join.take(){j.join().map_err(|_|io::Error::other("report writer panicked"))??;}Ok(())
 }
}
impl Write for Report{
 fn write(&mut self,b:&[u8])->io::Result<usize>{if self.buf.len().saturating_add(b.len())>256*1024{return Err(io::Error::other("report batch exceeds bound"));}self.buf.extend_from_slice(b);Ok(b.len())}
 fn flush(&mut self)->io::Result<()>{
  if self.buf.is_empty(){return Ok(());}
  let batch=std::mem::take(&mut self.buf);
  match self.tx.as_ref().ok_or_else(||io::Error::other("report closed"))?.try_send(batch){
   Ok(())=>Ok(()),
   Err(TrySendError::Full(b))=>{self.buf=b;Err(io::Error::other("report writer backpressure; stopping rather than blocking video or losing results"))},
   Err(TrySendError::Disconnected(b))=>{self.buf=b;Err(io::Error::other("report writer disconnected"))},
  }
 }
}
impl Drop for Report{fn drop(&mut self){let _=self.finish();}}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn ordered_durable(){let path=std::env::temp_dir().join(format!("gv-b425-{}.txt",std::process::id()));let mut r=Report::new(File::create(&path).unwrap()).unwrap();writeln!(r,"first").unwrap();r.flush().unwrap();writeln!(r,"second").unwrap();r.finish().unwrap();assert_eq!(std::fs::read_to_string(&path).unwrap(),"first\nsecond\n");std::fs::remove_file(path).unwrap();}
}
