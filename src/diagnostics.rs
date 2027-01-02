//! Privacy-conscious diagnostics for experimental xgpuconsole and 720p playback.
//! Logs only fixed stage names and allowlisted server error codes. Never log tokens,
//! session IDs, authorization headers, user names, raw server bodies, or identifiers.
mod archive;
mod rtc;
pub(crate) use rtc::{RtcCycle, RtcWindow, VideoWork};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DIR: &str = "ux0:data/green-vita";
static LOG_STATUS: AtomicU64 = AtomicU64::new(0);
static SESSION:AtomicU64=AtomicU64::new(0);
static NEXT_SESSION:AtomicU64=AtomicU64::new(0);
enum Event{Record{session:u64,stage:String,result:String},Begin(u64),End{session:u64,ack:std::sync::mpsc::Sender<bool>},Benchmark{session:u64,lines:Vec<(String,String)>}}
pub(crate) fn begin_comparison_session(){
    let session=NEXT_SESSION.fetch_add(1,Ordering::Relaxed)+1;
    if send_control(Event::Begin(session)){SESSION.store(session,Ordering::Release);}else{SESSION.store(0,Ordering::Release);}
}
pub(crate) fn end_comparison_session(){
    let session=SESSION.swap(0,Ordering::AcqRel);if session==0{return;}
    let (tx,rx)=std::sync::mpsc::channel();
    if !send_control(Event::End{session,ack:tx})||rx.recv_timeout(Duration::from_secs(3)).ok()!=Some(true){LOG_STATUS.store(2,Ordering::Relaxed);eprintln!("diagnostic archive final sync failed or timed out");}
}
// Only lifecycle callers may wait; playback telemetry remains nonblocking.
fn send_control(mut e:Event)->bool{
    initialize();let Some(Some(tx))=SENDER.get()else{return false;};
    let start=Instant::now();
    loop{match tx.try_send(e){Ok(())=>return true,Err(std::sync::mpsc::TrySendError::Full(v)) if start.elapsed()<Duration::from_millis(500)=>{e=v;std::thread::sleep(Duration::from_millis(5));},Err(_)=>{LOG_STATUS.store(2,Ordering::Relaxed);DROPPED.fetch_add(1,Ordering::Relaxed);return false;}}}
}
pub(crate) fn log_status()->u64{LOG_STATUS.load(Ordering::Relaxed)}
const QUEUE_CAPACITY: usize = 256;
static SENDER: OnceLock<Option<SyncSender<Event>>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);
static LAST_METRIC: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// A short status line; no dynamic user-provided data is accepted.
pub(crate) fn step(stage: &'static str, result: &'static str) {
    write_record(stage, result);
}

/// Collapse a server error down to an allowlisted diagnostic reason.
pub(crate) fn error_code(message: &str) -> &'static str {
    if message.contains("400") && (message.to_ascii_lowercase().contains("unexpected host format or region") || message.to_ascii_lowercase().contains("unexpected host origin") || message.contains("xCloud region mismatch")) {
        "HTTP_400_REGION_MISMATCH"
    } else if message.contains("DeviceTypeNotAllowed") {
        "DeviceTypeNotAllowed"
    } else if message.contains("OfferingDoesNotContainTitle") {
        "OfferingDoesNotContainTitle"
    } else if message.contains("OfferingAccessDenied") {
        "OfferingAccessDenied"
    } else if message.contains("SessionNotActive") {
        "SessionNotActive"
    } else if message.contains("SessionNotFound") {
        "SessionNotFound"
    } else if message.contains("403") {
        "HTTP_403"
    } else if message.contains("401") {
        "HTTP_401"
    } else if message.contains("400") {
        "HTTP_400"
    } else if message.contains("404") {
        "HTTP_404"
    } else if message.contains("429") {
        "HTTP_429"
    } else if message.contains("500") || message.contains("502")
        || message.contains("503") || message.contains("504") {
        "HTTP_5XX"
    } else if message.contains("timed out") || message.contains("timeout") {
        "TIMEOUT"
    } else {
        "UNCLASSIFIED_FAILURE"
    }
}

pub(crate) fn failure(stage: &'static str, error: &str) {
    write_record(stage, error_code(error));
}

/// The catalog can return a device allowlist, but this isn't an entitlement.
/// Never assume a title is playable just because it is present in the catalog.
pub(crate) fn allowed_devices(devices: &[String]) {
    if devices.is_empty() {
        step("catalog_device_restriction", "NOT_LISTED_OR_UNRESTRICTED");
        return;
    }
    // Only known public device class labels, never opaque strings from the server.
    let known = ["XBOXONE", "SCARLETT", "SAMSUNGTV", "WINDOWS", "ANDROID", "IOS", "WEB"];
    let allowed: Vec<&str> = known.into_iter()
        .filter(|k| devices.iter().any(|d| d.eq_ignore_ascii_case(k)))
        .collect();
    let description = if allowed.is_empty() {
        "OTHER_DEVICE_CLASSES".to_owned()
    } else {
        allowed.join(",")
    };
    write_record("catalog_allowed_device_types", &description);
}

pub(crate) fn video_resolution(width: u32, height: u32) {
    if width > 1280 || height > 720 {
        step("server_video_resolution", "ABOVE_720P_REJECTED");
    } else {
        step("server_video_resolution", "AT_OR_BELOW_720P");
    }
}

/// Only aggregate numeric measurements produced locally, never remote text.
pub(crate) fn metrics(rx_kbps: u64, jitter_us: u64, gaps: u64, late: u64, drops: u64, errors: u64, requested_kbps: u64, waiting: bool) {
    // HUD remains live; disk telemetry is sampled only once per five seconds.
    let Ok(mut last) = LAST_METRIC.try_lock() else { return; };
    if last.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) { return; }
    *last = Some(Instant::now());
    drop(last);
    let m = &crate::streaming::video::metrics::METRICS;
    write_record("stream_metrics", &format!(
        "rx_kbps={rx_kbps} requested_kbps={requested_kbps} jitter_us={jitter_us} gaps={gaps} late={late} drops={drops} errors={errors} waiting={waiting} input_us={} display_us={} pipe_us={} audio_ms={} audio_drops={}",
        m.input_dispatch_us.load(Ordering::Relaxed), m.display_queue_us.load(Ordering::Relaxed),
        m.total_video_pipeline_us.load(Ordering::Relaxed), m.audio_target_ms.load(Ordering::Relaxed),
        m.audio_drops.load(Ordering::Relaxed)));
    write_record("input_metrics", &crate::native_input::telemetry());
}

pub(crate) fn initialize() {
    let _=SENDER.get_or_init(||{
        let (tx,rx)=sync_channel::<Event>(QUEUE_CAPACITY);
        std::thread::Builder::new().name("green-vita-diagnostics".into()).spawn(move||{
            let dir=std::path::Path::new(DIR).join("diagnostics-sessions");
            if std::fs::create_dir_all(&dir).is_err(){LOG_STATUS.store(2,Ordering::Relaxed);}
            let started=Instant::now();
            let epoch=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
            let header=format!("GreenVita {} | build {} | engine=MODERN | profile=B478_INTERNAL_544 | binary_commit={} | UTC epoch_ms {} | redacted local diagnostics",env!("CARGO_PKG_VERSION"),crate::experimental::build_id(),option_env!("GV_BINARY_COMMIT").unwrap_or("unrecorded-local"),epoch);
            let open=|session|{let opened=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();archive::Archive::open(&dir,opened,session,crate::experimental::build_id(),&header)};
            // Startup retention also runs when no new stream is started.
            // All deletion stays on the diagnostic writer, never the renderer.
            let retention_ok=archive::prune(&dir,"session","",epoch).is_ok();
            let mut boot=open(0).ok();
            if let Some(a)=boot.as_mut(){
                let status=if retention_ok{"2D_STARTUP_OK"}else{"STARTUP_PRUNE_FAILED"};
                let _=a.record("log_retention",status,&format!("log_retention: {status}"));
                let _=a.flush();
            }
            let mut active:Option<archive::Archive>=None;
            let mut sequence=0u64;
            let mut last_prune=Instant::now();
            loop{
                // Expire inactive pairs even if the app remains open.
                if last_prune.elapsed()>=Duration::from_secs(3600){
                    let now=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
                    let boot_stem=boot.as_ref().map_or("",|a|a.stem());
                    let session_stem=active.as_ref().map_or("",|a|a.stem());
                    let boot_ok=archive::prune(&dir,"boot",boot_stem,now).is_ok();
                    let session_ok=archive::prune(&dir,"session",session_stem,now).is_ok();
                    if !boot_ok || !session_ok {LOG_STATUS.store(2,Ordering::Relaxed);}
                    last_prune=Instant::now();
                }
                let first=match rx.recv_timeout(Duration::from_secs(60)){
                    Ok(event)=>event,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected)=>break,
                };
                for event in std::iter::once(first).chain(rx.try_iter().take(QUEUE_CAPACITY)){
                    sequence=sequence.saturating_add(1);
                    let mut ok=true;
                    match event{
                        Event::Begin(session)=>{
                            if let Some(mut a)=active.take(){let _=a.finish("SUPERSEDED",DROPPED.load(Ordering::Relaxed));}
                            active=open(session).ok();
                            ok=active.as_mut().is_some_and(|a|a.record("comparison_session","BEGIN",&format!("comparison_session: BEGIN session={session}")).is_ok()&&a.flush().is_ok());
                        }
                        Event::End{session,ack}=>{
                            ok=if active.as_ref().is_some_and(|a|a.session==session){
                                let mut a=active.take().unwrap();
                                a.finish("NORMAL_STOP",DROPPED.load(Ordering::Relaxed)).is_ok()
                            }else{false};
                            let _=ack.send(ok);
                        }
                        Event::Record{session,stage,result}=>{
                            let line=format!("  {sequence} +{}ms dropped={} engine=MODERN session={session} {stage}: {result}",started.elapsed().as_millis(),DROPPED.load(Ordering::Relaxed));
                            let target=if session==0{boot.as_mut()}else{active.as_mut().filter(|a|a.session==session)};
                            ok=target.is_some_and(|a|a.record(&stage,&result,&line).is_ok());
                        }
                        Event::Benchmark{session,lines}=>{
                            let target=if session==0{boot.as_mut()}else{active.as_mut().filter(|a|a.session==session)};
                            ok=target.is_some_and(|a|a.benchmark(&lines).is_ok());
                        }
                    }
                    if !ok{DROPPED.fetch_add(1,Ordering::Relaxed);LOG_STATUS.store(2,Ordering::Relaxed);}else{LOG_STATUS.store(1,Ordering::Relaxed);}
                }
                for a in [&mut boot,&mut active].into_iter().flatten(){if a.flush().is_err(){LOG_STATUS.store(2,Ordering::Relaxed);}}
            }
        }).ok().map(|_|tx)
    });
}
fn enqueue(e:Event){
    initialize();if let Some(Some(tx))=SENDER.get(){if tx.try_send(e).is_err(){DROPPED.fetch_add(1,Ordering::Relaxed);}}else{LOG_STATUS.store(2,Ordering::Relaxed);}
}
fn write_record(stage:&str,result:&str){
    enqueue(Event::Record{session:SESSION.load(Ordering::Acquire),stage:stage.to_owned(),result:result.to_owned()});
}

#[cfg(test)]
mod tests {
    use super::error_code;

    #[test]
    fn server_errors_are_redacted() {
        assert_eq!(error_code("DeviceTypeNotAllowed, secret=abc"), "DeviceTypeNotAllowed");
        assert_eq!(error_code("unknown token abc"), "UNCLASSIFIED_FAILURE");
        assert_eq!(error_code("HTTP 403 forbidden"), "HTTP_403");
    }
}

static LAST_HUD:std::sync::Mutex<Option<Instant>>=std::sync::Mutex::new(None);
pub(crate) fn hud_metrics(h:&crate::streaming::hud::StreamHud){
    let Ok(mut last)=LAST_HUD.try_lock() else{return;};if last.is_some_and(|at|at.elapsed()<Duration::from_secs(5)){return;}*last=Some(Instant::now());drop(last);
    let m=&h.playback;
    write_record("video_flow_sample",&format!("source_fps_x100={} decoded={} presented={} skipped={} replaced={} queue_full={} output_replacements={} catch_up_replacements={} stale_handoffs={} resyncs={} resets={} scope=hud_snapshot",h.source_fps.map_or(0,|v|(v*100.0) as u64),m.decoded,m.presented,m.skipped,m.replaced,m.queue_full,m.output_replacements,m.catch_up_replacements,m.stale_handoffs,m.resyncs,m.resets));
    if let Some(s)=m.stages{write_record("video_stages",&format!("queue_us={} texture_us={} decode_us={} decoder_age_us={} decoder_pending={} display_us={} pre_present_us={} claim_us={} draw_us={} present_call_us={} total_us={} mean_us={} max_us={} samples={} depth={} stale_handoffs={} output_replacements={} catch_up_replacements={} p95_us={} gap_p95_us={} wakes={} swaps_saved={} mode={}",s.decode.queue_us,s.decode.texture_us,s.decode.decode_us,s.decode.decoder_age_us,s.decode.decoder_pending,s.display_us,s.pre_present_us,s.claim_us,s.draw_us,s.present_call_us,s.total_us,m.pipeline_avg_us,m.pipeline_max_us,m.stage_samples,m.queue_depth,m.stale_handoffs,m.output_replacements,m.catch_up_replacements,m.pipeline_p95_us,m.gap_p95_us,m.frame_wakes,m.idle_swaps_saved,crate::settings::latency_mode()));}
    let (n,last,avg,max)=crate::native_input::change_metrics();
    write_record("latency_lab",&format!("session_secs={} audio_target_ms={} audio_sdl_ms={} audio_batch_gap_ema_us={} audio_trim_frames={} telemetry_missed={} raw_busy_reads={} raw_changes={} raw_change_last_us={} raw_change_avg_us={} raw_change_max_us={} nack_grace_ms={} late_unrequested={} missing_expired={} missing_untracked={}",h.session_secs,m.audio_ms,m.audio_queued_ms,m.audio_arrival_us,m.audio_trim_frames,m.telemetry_missed,crate::native_input::busy_reads(),n,last,avg,max,h.nack_grace_ms,h.unrequested_late,h.expired_missing,h.untracked_missing));
    use crate::streaming::video::metrics::{AUDIO_REFILLS,AUDIO_DEVICE_PERIOD_US,AUDIO_PLC_FRAMES,AUDIO_HANDOFF_DROPS,AUDIO_HANDOFF_MAX_US};
    write_record("opennow_lab",&format!("decoder={} textures={} format={} plc_frames={} audio_handoff_drops={} audio_handoff_max_us={}",crate::experimental::decoder_name(),crate::experimental::texture_count(),crate::experimental::texture_format(),AUDIO_PLC_FRAMES.load(Ordering::Relaxed),AUDIO_HANDOFF_DROPS.load(Ordering::Relaxed),AUDIO_HANDOFF_MAX_US.load(Ordering::Relaxed)));
    write_record("audio_refill",&format!("refills_without_rebuffer={} device_period_us={}",AUDIO_REFILLS.load(Ordering::Relaxed),AUDIO_DEVICE_PERIOD_US.load(Ordering::Relaxed)));
    if let Some(r)=h.rtt{write_record("ice_rtt",&format!("current_us={} average_us={} responses={} observed_age_ms={}",r.current_us,r.average_us,r.responses,r.age().as_millis()));}
}

pub(crate) fn flow_window(h:&crate::streaming::hud::StreamHud,rtc:RtcWindow,rtp_gap:u64,udp_gap:u64){
    let pump_gap=rtc.gap_us;
    write_record("b477_rtc",&rtc.report(h.session_secs,udp_gap));
    let m=&h.playback;
    let (rtt,age)=h.rtt.map_or((0,0),|r|(r.current_us,r.age().as_millis()));
    write_record("b476_flow",&format!(
        "t_s={} window_ms={:.0} decoded={} presented={} gap_max_us={} long_gaps={} pipe_max_us={} pump_gap_us={pump_gap} rtp_gap_us={rtp_gap} rtt_us={rtt} rtt_age_ms={age} jitter_us={} rx_kbps={} requested_kbps={} waiting={} drops={} expired={} untracked={} queue_full={} audio_drops={} telemetry_missed={}",
        h.session_secs,h.elapsed*1000.0,m.decoded,m.presented,m.gap_max_us,m.long_gaps,m.pipeline_max_us,
        h.jitter_us,h.video_bps/1000,h.requested_bps/1000,h.waiting,h.dropped,h.expired_missing,h.untracked_missing,m.queue_full,m.audio_drops,m.telemetry_missed));
}

pub(crate) fn cloud_rate(before:u32,after:u32,packets:u64,damage:u64,pressure:bool,severe_pressure:bool){
    write_record("b476_rate",&format!("old_kbps={} new_kbps={} packets={packets} damaged={damage} pressure={pressure} severe_pressure={severe_pressure}",before/1000,after/1000));
}

pub(crate) fn benchmark_result(r:&crate::streaming::benchmark::Report){
    let mut lines=vec![("benchmark60_lab".to_owned(),format!("decoder={} textures={} format={} b459_policy=EARLY_NV12_B457_PACING",crate::experimental::decoder_name(),crate::experimental::texture_count(),crate::experimental::texture_format()))];
    let target=if crate::experimental::texture_format()=="RGBA8888"{16_000}else{12_000};
    lines.push(("b476_target".to_owned(),format!("output=BASELINE_544 target_median_us={target} verdict={}",r.target_verdict(target))));
    for (stage,d) in [("benchmark60_pipeline",r.pipeline),("benchmark60_interval",r.gap),("benchmark60_claim",r.claim),("benchmark60_decoder_age",r.decoder_age)]{
        lines.push((stage.to_owned(),format!("mode={} profile={} cadence_fps={} window_s={} samples={} omitted={} min_us={} avg_us={} median_us={} p95_us={} p99_us={} max_us={} direct_wakes={} presented={} unmatched={}",r.mode,r.profile,r.cadence,r.seconds,d.count,d.omitted,d.min,d.avg,d.median,d.p95,d.p99,d.max,r.direct_wakes,r.presented,r.unmatched)));
    }
    enqueue(Event::Benchmark{session:SESSION.load(Ordering::Acquire),lines});
}

/// Report numeric stream metadata only, on first output or a metadata change.
pub(crate) fn decoder_color_info(color:[u8;4],csc:u8){
    write_record("decoder_color",&format!("primaries={} transfer={} matrix={} full_range={} csc={}",color[0],color[1],color[2],color[3],csc));
}

/// Five-second public decoder window. Pending counts are unmatched submitted PTS,
/// not a direct measurement of the hardware DPB size.
pub(crate) fn decoder_buffer_info(outputs:u64,empty:u64,peak_empty:u32,pending:usize,peak_pending:usize,call_avg_us:u64,call_max_us:u64,lag_x100:u64,lag_max:u64){
    write_record("decoder_buffer",&format!("outputs={outputs} no_output={empty} max_empty_run={peak_empty} pending_pts={pending} peak_pending_pts={peak_pending} call_avg_us={call_avg_us} call_max_us={call_max_us} pts_lag_frames_x100={lag_x100} pts_lag_max={lag_max}"));
}

pub(crate) fn decoder_sps_info(profile:u8,flags:u8,level:u8,refs:u32,restriction:Option<(u32,u32)>,poc2:bool,applied:bool){
    write_record("decoder_sps",&format!("profile={profile} flags={flags:02x} level={level} refs={refs} restriction={restriction:?} poc2={poc2} tightened={applied}"));
}


pub(crate) fn decoder_config_info(w:u32,h:u32,ow:u32,oh:u32,refs:u32,phy:bool){write_record("decoder_config",&format!("decode={w}x{h} output={ow}x{oh} refs={refs} output_slots=1 phycont={phy}"));}
pub(crate) fn decoder_negotiated_info(w:u32,h:u32,pps:bool){write_record("decoder_negotiated",&format!("idr={w}x{h} pps={pps}"));}
pub(crate) fn decoder_startup_info(seq:u64,pending:usize,elapsed_us:u64){write_record("decoder_startup",&format!("first_output_au={seq} pending_pts={pending} elapsed_us={elapsed_us}"));}
pub(crate) fn decoder_lag_change(before:Option<u64>,after:u64,pending:usize){write_record("decoder_lag",&format!("before={before:?} after={after} pending_pts={pending}"));}
pub(crate) fn decoder_empty_info(seq:u64,pending:usize,call_us:u64){write_record("decoder_empty",&format!("au={seq} pending_pts={pending} call_us={call_us}"));}

pub(crate) fn cadence_change(old:u8,new:u8){write_record("decoder_cadence",&format!("before_fps={old} after_fps={new}"));}
pub(crate) fn decoder_clean_start(skipped:u64,period:u64){write_record("decoder_clean_start",&format!("skipped_before_idr={skipped} period_us={period}"));}
pub(crate) fn decoder_cadence_input(seq:u64,pts:u64,period:u64,gap:u64,mask:u32,bytes:usize){write_record("decoder_empty_input",&format!("au={seq} pts90k={pts} period_us={period} submit_gap_us={gap} nal_mask=0x{mask:08x} bytes={bytes}"));}
pub(crate) fn decoder_cadence_window(period:u64,over:u64,matched:u64,vcl:u64,other:u64){write_record("decoder_cadence_window",&format!("period_us={period} age_over_100ms={over} matched={matched} empty_vcl={vcl} empty_other={other}"));}

pub(crate) fn decoder_prepare_info(ok:bool,generation:u64,elapsed_us:u64){let status=if ok{"PREPARED"}else{"PREPARE_FAILED_RETRY_AT_IDR"};write_record("b445_recovery",&format!("{status} generation={generation} elapsed_us={elapsed_us}"));}
pub(crate) fn decoder_queue_recovered_after_prepare(rejected:u64){write_record("decoder_queue_recovered",&format!("rejected={rejected} generation_unchanged=false"));}
pub(crate) fn decoder_queue_recovered(rejected:u64){write_record("decoder_queue_recovered",&format!("rejected={rejected} generation_unchanged=true"));}

pub(crate) fn decoder_allocation_attempt(refs:u32,phy:bool,ok:bool,bytes:u32){write_record("decoder_allocation",&format!("refs={refs} phycont={phy} ok={ok} allocated_bytes={bytes}"));}
pub(crate) fn decoder_clocks(c:[i32;4]){write_record("decoder_clocks",&format!("arm={} bus={} gpu={} xbar={}",c[0],c[1],c[2],c[3]));}
pub(crate) fn decoder_calls_by_result(s:&crate::streaming::video::timing::CallStats){let a=&s.picture;let b=&s.empty;write_record("decoder_call_classes",&format!("picture_n={} picture_avg_us={} picture_max_us={} picture_over_16ms={} empty_n={} empty_avg_us={} empty_max_us={} empty_over_16ms={}",a.n,a.avg(),a.max,a.slow,b.n,b.avg(),b.max,b.slow));}

pub(crate) fn decoder_pacing_window(s:&crate::streaming::video::timing::PaceStats,period:u64){write_record("decoder_pacing",&format!("feed_period_us={period} floor_us={} intervals={} min_gap_us={} avg_gap_us={} short_gaps={} paced_calls={} wait_avg_us={} wait_max_us={}",crate::streaming::video::timing::feed_floor_us(period),s.intervals,s.min_gap,s.gap_sum/s.intervals.max(1),s.short,s.waited,s.wait_sum/s.waited.max(1),s.wait_max));}

pub(crate) fn decoder_au_window(applied:u64,bypassed:u64,disabled:u64,input:u64,es:u64,prep:u64,max:u64){write_record("decoder_au_normalization",&format!("applied={applied} bypassed={bypassed} disabled={disabled} input_bytes={input} es_bytes={es} added_bytes={} prep_avg_us={} prep_max_us={max}",es.saturating_sub(input),prep/(applied+bypassed).max(1)));}

pub(crate) fn decoder_pull_window(s:&crate::streaming::video::timing::PullStats,pending:usize){write_record("decoder_pull",&format!("calls={} pictures={} empty={} errors={} skipped={} avg_us={} max_us={} pending={pending} probes={} probe_pictures={} probe_empty={} probe_skipped={}",s.calls,s.pictures,s.empty,s.errors,s.skipped,s.total_us/s.calls.max(1),s.max_us,s.probes,s.probe_pictures,s.probe_empty,s.probe_skipped));if s.probes>0||s.probe_output_busy>0{write_record("decoder_probe_delays",&format!("delays_us={:?} calls={:?} pictures={:?} call_total_us={:?} wait_total_us={:?} output_age_total_us={:?} useful={:?} one_pending_outputs={} probe_output_busy={}",crate::streaming::video::timing::PROBE_DELAYS,s.arm_calls,s.arm_pictures,s.arm_us,s.arm_wait_us,s.arm_age_us,s.arm_useful,s.one_pending,s.probe_output_busy));}}

pub(crate) fn home_reorder_window(grace:u64,changes:u64,extended:u64,missing:usize,jitter:u64,rtt:Option<u64>){write_record("b393_home_reorder",&format!("grace_ms={grace} changes={changes} extended_packets={extended} missing={missing} jitter_us={jitter} rtt_us={rtt:?}"));}
pub(crate) fn home_catchup_window(period:u64,count:u64,saved:u64){write_record("b393_home_catchup",&format!("period_us={period} accelerated_waits={count} scheduled_wait_saved_us={saved} scope=scheduled_not_physical"));}
pub(crate) fn home_bitrate_change(before:u32,after:u32,damage:u64,pressure:bool){write_record("b393_home_bitrate",&format!("before_bps={before} after_bps={after} damaged_frames={damage} pressure={pressure} scope=remb_request"));}

pub(crate) fn integrity_window(fast_reports:u64,fast_report_packets:u64,texture_resyncs:u64){write_record("b394_integrity_window",&format!("expedited_nack_reports={fast_reports} packets_in_expedited_reports={fast_report_packets} texture_resyncs={texture_resyncs}"));}

pub(crate) fn home_damage_window(network:u64,queue:u64){write_record("home_b422_damage",&format!("network_assemblies={network} queue_rejections={queue} scope=session_cumulative"));}

// Aggregate only actual scheduled wait reductions relative to B422; not photon latency.
pub(crate) fn b426_recovery_window(home:bool,count:u64,saved:u64){write_record("b426_recovery_30",&format!("path={} period_us=33333 accelerated_waits={count} scheduled_wait_saved_us={saved} scope=scheduled_not_physical",if home{"HOME"}else{"CLOUD"}));}

pub(crate) fn b429_recovery_window(home:bool,count:u64,saved:u64){write_record("b429_recovery_60",&format!("path={} period_us=16667 accelerated_waits={count} scheduled_wait_saved_us={saved} scope=scheduled_not_physical",if home{"HOME"}else{"CLOUD"}));}

pub(crate) fn internal_api_event(stage:&str,rc:i32,bytes:u32){write_record("b438_internal_api",&format!("stage={stage} rc={rc:#x} bytes={bytes}"));}
pub(crate) fn internal_api_window(w:crate::streaming::video::timing::ApiWindow){
    write_record("b438_internal_window",&format!(
        "submit_n={} submit_mean_us={} get_n={} get_mean_us={} submit_max_us={} submit_peak_bytes={} get_max_us={} get_peak_bytes={}",
        w.submits,w.submit_us/w.submits.max(1),w.gets,w.get_us/w.gets.max(1),
        w.submit_peak.0,w.submit_peak.1,w.get_peak.0,w.get_peak.1));
}

pub(crate) fn lab_clock_set(name:&str,requested:i32,rc:i32){write_record("lab_clock_set",&format!("clock={name} requested_mhz={requested} rc={rc:#x}"));}
pub(crate) fn lab_clock_restore(want:[i32;4],actual:[i32;4]){write_record("lab_clock_restore",&format!("requested={want:?} actual={actual:?} match={}",want==actual));}

pub(crate) fn rc30_window(w:&crate::streaming::video::timing::Rc30Window,pending:usize,next_phase:u64){write_record("b451_pull30_window",&format!("pending={pending} next_phase_us={next_phase} {w:?}"));}

pub(crate) fn b459_gap(gap:u64,queue:u64,decoder:u64,display:u64,cadence:u8){
    write_record("b459_present_gap",&format!("gap_us={gap} queue_us={queue} decoder_age_us={decoder} display_us={display} cadence_fps={cadence} policy=EARLY_NV12_B457_PACING"));
}
