//! Observational metrics; original sentinel PTS cannot identify returned pictures.
use std::{io::Write,sync::{OnceLock,mpsc::{SyncSender,sync_channel},atomic::{AtomicU64,Ordering}},time::{Instant,SystemTime,UNIX_EPOCH}};
static TX:OnceLock<Option<SyncSender<String>>>=OnceLock::new();
static SID:AtomicU64=AtomicU64::new(0);
static CALLS:AtomicU64=AtomicU64::new(0);
static CALL_US:AtomicU64=AtomicU64::new(0);
static OUTPUTS:AtomicU64=AtomicU64::new(0);
static CLAIMS:AtomicU64=AtomicU64::new(0);
static ERRORS:AtomicU64=AtomicU64::new(0);
static PERIOD:AtomicU64=AtomicU64::new(0);
static LAST:std::sync::Mutex<Option<Instant>>=std::sync::Mutex::new(None);
static DROPPED:AtomicU64=AtomicU64::new(0);
pub(crate) fn init(){
    TX.get_or_init(||{let(tx,rx)=sync_channel::<String>(64);std::thread::Builder::new().name("legacy-log".into()).spawn(move||{
        let root="ux0:data/xcloud-rust";let _=std::fs::create_dir_all(root);let epoch=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let path=format!("{root}/connection-status-legacy-018-{epoch}.txt");
        let Ok(mut f)=std::fs::OpenOptions::new().create_new(true).write(true).open(path)else{return;};
        let _=writeln!(f,"GreenVita 0.3.6-beta.2 | engine=LEGACY | upstream_version=0.1.8 | stream_base=ae2625d295b4fba005a769b1309fd70dcd6cb63f | binary_commit={} | epoch={epoch} | pts_identity=UNVERIFIED",option_env!("GV_BINARY_COMMIT").unwrap_or("unrecorded-local"));
        let started=Instant::now();for i in 0..2048{let Ok(s)=rx.recv()else{break;};let _=writeln!(f,"{i} +{}ms dropped={} {s}",started.elapsed().as_millis(),DROPPED.load(Ordering::Relaxed));let _=f.flush();}
    }).ok().map(|_|tx)});
}
fn log(s:String){if let Some(Some(tx))=TX.get(){if tx.try_send(format!("engine=LEGACY session={} {s}",SID.load(Ordering::Relaxed))).is_err(){DROPPED.fetch_add(1,Ordering::Relaxed);}}}
pub(crate) fn begin(){SID.fetch_add(1,Ordering::Relaxed);for v in [&CALLS,&CALL_US,&OUTPUTS,&CLAIMS,&ERRORS,&PERIOD]{v.store(0,Ordering::Relaxed);}if let Ok(mut l)=LAST.lock(){*l=Some(Instant::now());}log("comparison_session: BEGIN".into());}
pub(crate) fn end(){log("comparison_session: END".into());}
pub(crate) fn call(us:u64,picture:bool,error:bool){CALLS.fetch_add(1,Ordering::Relaxed);CALL_US.fetch_add(us,Ordering::Relaxed);if picture{OUTPUTS.fetch_add(1,Ordering::Relaxed);}if error{ERRORS.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn claimed(){CLAIMS.fetch_add(1,Ordering::Relaxed);}
pub(crate) fn period(us:u64){if (8_000..=100_000).contains(&us){PERIOD.store(us,Ordering::Relaxed);}}
pub(crate) fn sample(size:Option<(u32,u32)>){
    let Ok(mut l)=LAST.try_lock()else{return;};let Some(at)=*l else{return;};let ms=at.elapsed().as_millis() as u64;if ms<5000{return;}*l=Some(Instant::now());drop(l);
    let calls=CALLS.swap(0,Ordering::Relaxed);let sum=CALL_US.swap(0,Ordering::Relaxed);let outs=OUTPUTS.swap(0,Ordering::Relaxed);let claims=CLAIMS.swap(0,Ordering::Relaxed);let errors=ERRORS.swap(0,Ordering::Relaxed);
    let(w,h)=size.unwrap_or((0,0));let m=&crate::streaming::video::metrics::METRICS;
    log(format!("comparison_window: window_ms={ms} server_announced_width={w} server_announced_height={h} source_period_us={} calls={calls} call_avg_us={} decoded={outs} claimed={claims} errors={errors} queue_full_counter={} resets_total={} resyncs_total={} current_input_au_age_unverified_us={} verified_pipeline_us=NA",PERIOD.load(Ordering::Relaxed),sum/calls.max(1),m.queue_full.load(Ordering::Relaxed),m.resets.load(Ordering::Relaxed),m.resyncs.load(Ordering::Relaxed),m.pipeline_age_us.load(Ordering::Relaxed)));
}
