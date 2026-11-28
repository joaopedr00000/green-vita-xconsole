//! Privacy-conscious diagnostics for experimental xgpuconsole and 720p playback.
//! Logs only fixed stage names and allowlisted server error codes. Never log tokens,
//! session IDs, authorization headers, user names, raw server bodies, or identifiers.
mod retention;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DIR: &str = "ux0:data/xcloud-rust";
static LOG_STATUS: AtomicU64 = AtomicU64::new(0);
pub(crate) fn log_status()->u64{LOG_STATUS.load(Ordering::Relaxed)}
const MAX_EVENTS: usize = 512;
const QUEUE_CAPACITY: usize = 128;
static SENDER: OnceLock<Option<SyncSender<String>>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);
static LAST_METRIC: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// A short status line; no dynamic user-provided data is accepted.
pub(crate) fn step(stage: &'static str, result: &'static str) {
    write_record(stage, result);
}

/// Collapse a server error down to an allowlisted diagnostic reason.
pub(crate) fn error_code(message: &str) -> &'static str {
    if message.contains("DeviceTypeNotAllowed") {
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
    let _ = SENDER.get_or_init(|| {
        let (tx, rx) = sync_channel::<String>(QUEUE_CAPACITY);
        std::thread::Builder::new().name("green-vita-diagnostics".into()).spawn(move || {
            let _ = std::fs::create_dir_all(DIR);
            let started = Instant::now();
            let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            use std::io::Write;
            let path=format!("{DIR}/connection-status-b{}.txt",crate::experimental::build_id());
            let previous=format!("{path}.previous");
            let mut sequence = 0u64;
            let mut segment_count = 0usize;
            let mut initialized=false;
            let mut cleanup_done=false;
            let mut file: Option<std::fs::File> = None;
            // Separate bounded trace, unaffected by the 512-record connection log rotation.
            let trace_path=format!("{DIR}/decoder-startup-b{}.txt",crate::experimental::build_id());
            let trace_previous=format!("{trace_path}.previous");
            let mut trace_file=None;
            let mut trace_count=0usize;
            let mut trace_initialized=false;
            while let Ok(first) = rx.recv() {
                for record in std::iter::once(first).chain(rx.try_iter().take(QUEUE_CAPACITY)) {
                    if record.starts_with("decoder_trace: ") {
                        if trace_count<4096{
                            if trace_file.is_none()&&!trace_initialized{
                                if std::path::Path::new(&trace_path).is_file(){
                                    let _=std::fs::remove_file(&trace_previous);
                                    let _=std::fs::rename(&trace_path,&trace_previous);
                                }
                                if !std::path::Path::new(&trace_path).exists(){
                                    if let Ok(mut t)=std::fs::File::create(&trace_path){
                                        if writeln!(t,"GreenVita {} | build {} | UTC epoch {} | bounded decoder trace",env!("CARGO_PKG_VERSION"),crate::experimental::build_id(),epoch).is_ok(){trace_file=Some(t);trace_initialized=true;}
                                    }
                                }
                            }
                            if let Some(t)=trace_file.as_mut(){
                                if writeln!(t,"+{}ms dropped={} {}",started.elapsed().as_millis(),DROPPED.load(Ordering::Relaxed),record).is_ok(){trace_count+=1;}else{trace_file=None;DROPPED.fetch_add(1,Ordering::Relaxed);}
                            }
                        }
                        continue;
                    }
                    if segment_count >= MAX_EVENTS {
                        file.take();
                        let _=std::fs::remove_file(&previous);
                        if std::fs::rename(&path,&previous).is_ok(){
                            initialized=false;segment_count=0;
                        }else{
                            // Preserve current data and retry rotation later.
                            LOG_STATUS.store(2,Ordering::Relaxed);
                            DROPPED.fetch_add(1,Ordering::Relaxed);continue;
                        }
                    }
                    if file.is_none(){
                        let opened=if initialized{
                            std::fs::OpenOptions::new().create(true).append(true).open(&path)
                        }else{std::fs::File::create(&path)};
                        if let Ok(mut out)=opened{
                            if initialized || writeln!(out,"GreenVita {} | build {} | UTC epoch {} | redacted local diagnostics",env!("CARGO_PKG_VERSION"),crate::experimental::build_id(),epoch).is_ok(){
                                initialized=true;file=Some(out);
                            }
                        }
                    }
                    sequence = sequence.saturating_add(1);
                    if let Some(out)=file.as_mut(){
                        if writeln!(out,"  {} +{}ms dropped={} {}",sequence,started.elapsed().as_millis(),DROPPED.load(Ordering::Relaxed),record).is_ok(){
                            segment_count+=1;
                        }else{file=None;LOG_STATUS.store(2,Ordering::Relaxed);DROPPED.fetch_add(1,Ordering::Relaxed);}
                    }else{LOG_STATUS.store(2,Ordering::Relaxed);DROPPED.fetch_add(1,Ordering::Relaxed);}
                }
                if let Some(t)=trace_file.as_mut(){if t.flush().is_err(){trace_file=None;DROPPED.fetch_add(1,Ordering::Relaxed);}}
                if let Some(out)=file.as_mut(){
                    if out.flush().is_ok(){
                        LOG_STATUS.store(1,Ordering::Relaxed);
                        if !cleanup_done{
                            cleanup_done=true;
                            let (removed,failed)=retention::prune(std::path::Path::new(DIR),crate::experimental::build_id());
                            sequence=sequence.saturating_add(1);
                            if writeln!(out,"  {} +{}ms dropped={} log_cleanup: removed={} failed={}",sequence,started.elapsed().as_millis(),DROPPED.load(Ordering::Relaxed),removed,failed).is_ok(){
                                segment_count+=1;
                                if out.flush().is_err(){file=None;LOG_STATUS.store(2,Ordering::Relaxed);}
                            }else{file=None;LOG_STATUS.store(2,Ordering::Relaxed);}
                        }
                    }
                    else{file=None;LOG_STATUS.store(2,Ordering::Relaxed);}
                }
                if file.is_none(){std::thread::sleep(Duration::from_secs(2));}
            }
        }).ok().map(|_| tx)
    });
}

fn write_record(stage: &str, result: &str) {
    initialize();
    if let Some(Some(tx)) = SENDER.get() {
        // All callers pass fixed internal labels or locally computed numeric aggregates.
        if tx.try_send(format!("{stage}: {result}")).is_err() {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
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
    if let Some(s)=m.stages{write_record("video_stages",&format!("queue_us={} texture_us={} decode_us={} decoder_age_us={} decoder_pending={} display_us={} pre_present_us={} claim_us={} draw_us={} present_call_us={} total_us={} mean_us={} max_us={} samples={} depth={} stale_handoffs={} output_replacements={} catch_up_replacements={} p95_us={} gap_p95_us={} wakes={} swaps_saved={} mode={}",s.decode.queue_us,s.decode.texture_us,s.decode.decode_us,s.decode.decoder_age_us,s.decode.decoder_pending,s.display_us,s.pre_present_us,s.claim_us,s.draw_us,s.present_call_us,s.total_us,m.pipeline_avg_us,m.pipeline_max_us,m.stage_samples,m.queue_depth,m.stale_handoffs,m.output_replacements,m.catch_up_replacements,m.pipeline_p95_us,m.gap_p95_us,m.frame_wakes,m.idle_swaps_saved,crate::settings::latency_mode()));}
    let (n,last,avg,max)=crate::native_input::change_metrics();
    write_record("latency_lab",&format!("session_secs={} audio_target_ms={} audio_sdl_ms={} audio_batch_gap_ema_us={} audio_trim_frames={} telemetry_missed={} raw_busy_reads={} raw_changes={} raw_change_last_us={} raw_change_avg_us={} raw_change_max_us={} nack_grace_ms={} late_unrequested={} missing_expired={} missing_untracked={}",h.session_secs,m.audio_ms,m.audio_queued_ms,m.audio_arrival_us,m.audio_trim_frames,m.telemetry_missed,crate::native_input::busy_reads(),n,last,avg,max,h.nack_grace_ms,h.unrequested_late,h.expired_missing,h.untracked_missing));
    use crate::streaming::video::metrics::{AUDIO_REFILLS,AUDIO_DEVICE_PERIOD_US,AUDIO_PLC_FRAMES,AUDIO_HANDOFF_DROPS,AUDIO_HANDOFF_MAX_US};
    write_record("opennow_lab",&format!("decoder={} textures={} format={} plc_frames={} audio_handoff_drops={} audio_handoff_max_us={}",crate::experimental::decoder_name(),crate::experimental::texture_count(),crate::experimental::texture_format(),AUDIO_PLC_FRAMES.load(Ordering::Relaxed),AUDIO_HANDOFF_DROPS.load(Ordering::Relaxed),AUDIO_HANDOFF_MAX_US.load(Ordering::Relaxed)));
    write_record("audio_refill",&format!("refills_without_rebuffer={} device_period_us={}",AUDIO_REFILLS.load(Ordering::Relaxed),AUDIO_DEVICE_PERIOD_US.load(Ordering::Relaxed)));
    if let Some(r)=h.rtt{write_record("ice_rtt",&format!("current_us={} average_us={} responses={} observed_age_ms={}",r.current_us,r.average_us,r.responses,r.age().as_millis()));}
}

pub(crate) fn benchmark_result(r:&crate::streaming::benchmark::Report){
    write_record("benchmark60_lab",&format!("decoder={} textures={} format={}",crate::experimental::decoder_name(),crate::experimental::texture_count(),crate::experimental::texture_format()));
    for (stage,d) in [("benchmark60_pipeline",r.pipeline),("benchmark60_interval",r.gap),("benchmark60_claim",r.claim),("benchmark60_decoder_age",r.decoder_age)]{
        write_record(stage,&format!("mode={} profile={} window_s={} samples={} omitted={} min_us={} avg_us={} median_us={} p95_us={} p99_us={} max_us={} direct_wakes={} presented={} unmatched={}",r.mode,r.profile,r.seconds,d.count,d.omitted,d.min,d.avg,d.median,d.p95,d.p99,d.max,r.direct_wakes,r.presented,r.unmatched));
    }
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

pub(crate) fn decoder_queue_recovered(rejected:u64){write_record("decoder_queue_recovered",&format!("rejected={rejected} generation_unchanged=true"));}

pub(crate) fn decoder_allocation_attempt(refs:u32,phy:bool,ok:bool,bytes:u32){write_record("decoder_allocation",&format!("refs={refs} phycont={phy} ok={ok} allocated_bytes={bytes}"));}
pub(crate) fn decoder_clocks(c:[i32;4]){write_record("decoder_clocks",&format!("arm={} bus={} gpu={} xbar={}",c[0],c[1],c[2],c[3]));}
pub(crate) fn decoder_calls_by_result(s:&crate::streaming::video::timing::CallStats){let a=&s.picture;let b=&s.empty;write_record("decoder_call_classes",&format!("picture_n={} picture_avg_us={} picture_max_us={} picture_over_16ms={} empty_n={} empty_avg_us={} empty_max_us={} empty_over_16ms={}",a.n,a.avg(),a.max,a.slow,b.n,b.avg(),b.max,b.slow));}

pub(crate) fn decoder_pacing_window(s:&crate::streaming::video::timing::PaceStats,period:u64){write_record("decoder_pacing",&format!("feed_period_us={period} floor_us={} intervals={} min_gap_us={} avg_gap_us={} short_gaps={} paced_calls={} wait_avg_us={} wait_max_us={}",crate::streaming::video::timing::feed_floor_us(period),s.intervals,s.min_gap,s.gap_sum/s.intervals.max(1),s.short,s.waited,s.wait_sum/s.waited.max(1),s.wait_max));}

static TRACE_ID:AtomicU64=AtomicU64::new(0);
pub(crate) fn decoder_trace_begin()->u64{let id=TRACE_ID.fetch_add(1,Ordering::Relaxed)+1;write_record("decoder_trace",&format!("instance={id} BEGIN"));id}
pub(crate) fn decoder_trace_feed(period:u64,raw:u64){write_record("decoder_trace",&format!("FEED_CHANGE period_us={period} raw_rtp_interval_us={raw}"));}
pub(crate) fn decoder_trace_event(id:u64,au:u64,event:&'static str,gap:u64){write_record("decoder_trace",&format!("instance={id} au={au} {event} gap_us={gap}"));}
pub(crate) fn decoder_trace_au(id:u64,au:u64,pts:u64,returned:Option<u64>,ordinal:Option<u64>,pending:usize,gap:u64,call:u64,period:u64,floor:u64,wait:u64,queue:u64,mask:u32,bytes:usize){
    write_record("decoder_trace",&format!("instance={id} au={au} pts={pts} returned_pts={returned:?} output_au={ordinal:?} lag={:?} pending={pending} gap_us={gap} call_us={call} feed_period_us={period} floor_us={floor} paced_wait_us={wait} queue_us={queue} nal_mask=0x{mask:08x} bytes={bytes}",ordinal.map(|o|au.saturating_sub(o))));
}
