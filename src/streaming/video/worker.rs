use super::decoder::{HwVideoDecoder,FrameTiming};
use super::metrics;
use super::{DecodedFrame, DecoderConfig, DirectVideoOutput};
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded, select_biased, unbounded};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

// Faster streams arrive in larger bursts. Keep the normal 30 fps limit small, but
// allow enough room for roughly 100 ms of compressed video near the observed 55 fps.
const MAX_PENDING_ACCESS_UNITS: usize = 8; // B429: bounded 60fps burst headroom

struct QueuedAccessUnit {
    data: Vec<u8>,
    queued_at: Instant,
    source_duration_us:Option<u64>,
    feed_period_us:u64,
    clean_idr:bool,
    rtp_timestamp:u32,nal_mask:u32,
    encoded_size:Option<(u32,u32)>,
    generation: u64,
    home:bool,
}

enum DecoderCommand {
    Reset,
    Prepare(u64),
    Stop,
}

pub(crate) type DecodeResult = Result<DecodedFrame, String>;

pub struct VideoDecodeWorker {
    home:bool,
    access_units: Sender<QueuedAccessUnit>,
    commands: Sender<DecoderCommand>,
    generation: Arc<AtomicU64>,
    failed_generation:Arc<AtomicU64>,
    primed_generation:Arc<AtomicU64>,
    recovery_waiting:AtomicBool,
    skip_until_idr:Arc<AtomicBool>,
    prepared_generation:Arc<AtomicU64>,
    fast_recovery:Arc<AtomicBool>,
    prepare_us:Arc<AtomicU64>,
    prepare_method:Arc<AtomicU64>,
    pub(crate) latest_result: Arc<Mutex<Option<DecodeResult>>>,
    pub(crate) result_ready: Arc<tokio::sync::Notify>,
}

impl VideoDecodeWorker {
    pub fn spawn(config: DecoderConfig, direct_output: Arc<DirectVideoOutput>,home:bool) -> Result<Self> {
        super::api_internal::select_backend(crate::settings::requested_video_quality());
        let decoder =
            HwVideoDecoder::new(config).context("failed to create hardware H264 decoder")?;
        metrics::clear_stages();
        direct_output.decoder_ready.store(true, Ordering::Release);
        let (access_units, worker_access_units) = bounded(MAX_PENDING_ACCESS_UNITS);
        let (commands, worker_commands) = unbounded();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_generation = Arc::clone(&generation);
        let failed_generation=Arc::new(AtomicU64::new(u64::MAX));
        let worker_failed_generation=Arc::clone(&failed_generation);
        let primed_generation=Arc::new(AtomicU64::new(u64::MAX));
        let worker_primed=Arc::clone(&primed_generation);
        let prepared_generation=Arc::new(AtomicU64::new(u64::MAX));
        let worker_prepared=Arc::clone(&prepared_generation);
        let skip_until_idr=Arc::new(AtomicBool::new(false));
        let worker_skip=Arc::clone(&skip_until_idr);
        let fast_recovery=Arc::new(AtomicBool::new(!std::path::Path::new("ux0:data/green-vita/b460-fast-recovery-off").exists()));
        let worker_fast=Arc::clone(&fast_recovery);
        let prepare_us=Arc::new(AtomicU64::new(0));
        let worker_prepare_us=Arc::clone(&prepare_us);
        let prepare_method=Arc::new(AtomicU64::new(0));
        let worker_prepare_method=Arc::clone(&prepare_method);
        let latest_result = Arc::new(Mutex::new(None));
        let worker_latest_result = Arc::clone(&latest_result);
        let result_ready = Arc::new(tokio::sync::Notify::new());
        let worker_result_ready = Arc::clone(&result_ready);
        let worker_direct_output = Arc::clone(&direct_output);

        std::thread::Builder::new()
            .name("green-vita-video-decode".to_owned())
            .spawn(move || {
                #[cfg(target_os = "vita")]
                pin_decoder_thread();
                run_decode_loop(
                    worker_access_units,
                    worker_commands,
                    worker_generation,
                    worker_failed_generation,
                    worker_primed,
                    worker_prepared,worker_fast,worker_prepare_us,worker_prepare_method,worker_skip,
                    worker_latest_result,
                    worker_result_ready,
                    decoder,
                    config,
                    worker_direct_output,
                )
            })
            .context("failed to spawn video decode worker")?;

        Ok(Self {
            home,
            access_units,
            commands,
            generation,
            failed_generation,
            primed_generation,
            recovery_waiting:AtomicBool::new(false),
            skip_until_idr,
            prepared_generation,fast_recovery,prepare_us,prepare_method,
            latest_result,
            result_ready,
        })
    }

    pub(crate) fn pending_count(&self)->usize{self.access_units.len()}
    pub(crate) fn offline_recovery_mode(&self,fast:bool){self.fast_recovery.store(fast,Ordering::Release);}
    // method 0=full, 1=instance, 2=fallback. The generation acquire in
    // recovery_accepts orders the measurements published by the worker.
    pub(crate) fn offline_prepare_info(&self)->(u64,u64){(self.prepare_us.load(Ordering::Acquire),self.prepare_method.load(Ordering::Acquire))}
    pub(crate) fn integrity_enabled(&self)->bool{!self.home}
    // Separate generation-tagged fault channel: a newer picture cannot overwrite it.
    pub(crate) fn reference_loss_pending(&self)->bool{!self.home&&self.failed_generation.load(Ordering::Acquire)==self.generation.load(Ordering::Acquire)}

    pub(crate) fn automatic_recovery(&self)->bool{super::api_internal::enabled()}
    pub(crate) fn recovery_accepts(&self,clean_idr:bool)->bool{
        super::timing::recovery_admission(self.recovery_waiting.load(Ordering::Acquire),self.prepared_generation.load(Ordering::Acquire)==self.generation.load(Ordering::Acquire),clean_idr)
    }
    pub fn submit_access_unit(&self, data: Vec<u8>, source_frame_duration_us: Option<u64>,clean_idr:bool,rtp_timestamp:u32,nal_mask:u32,encoded_size:Option<(u32,u32)>,feed_period_us:u64) -> bool {
        if !self.recovery_accepts(clean_idr){return false;}
        let generation=self.generation.load(Ordering::Acquire);
        let primed=self.primed_generation.load(Ordering::Acquire)==generation;
        let pending_limit=super::timing::queue_limit(Some(feed_period_us),primed,clean_idr).max(if source_frame_duration_us.is_some_and(|p|(13_000..=20_000).contains(&p)){6}else{4});
        let pending_limit=super::timing::b429_queue_limit(pending_limit,feed_period_us).min(MAX_PENDING_ACCESS_UNITS);
        if self.access_units.len() >= pending_limit {
            metrics::METRICS.queue_full.fetch_add(1, Ordering::Relaxed);
            return false;
        }

        let access_unit = QueuedAccessUnit {
            data,
            queued_at: Instant::now(),
            source_duration_us:source_frame_duration_us,
            feed_period_us,
            clean_idr,rtp_timestamp,nal_mask,encoded_size,
            generation,
            home:self.home,
        };
        match self.access_units.try_send(access_unit) {
            Ok(()) => {if clean_idr&&self.recovery_waiting.swap(false,Ordering::AcqRel){crate::diagnostics::step("b445_recovery","CLEAN_IDR_ACCEPTED");}true},
            Err(TrySendError::Full(_)) => {
                metrics::METRICS.queue_full.fetch_add(1, Ordering::Relaxed);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    pub fn reset_decoder(&self) {
        if self.automatic_recovery(){metrics::METRICS.resets.fetch_add(1,Ordering::Relaxed);self.begin_resync();return;}
        self.generation.fetch_add(1, Ordering::AcqRel);
        metrics::METRICS.resets.fetch_add(1, Ordering::Relaxed);
        let _ = self.commands.send(DecoderCommand::Reset);
    }

    // Broken reference: keep the live decoder and the current generation.
    // A clean IDR already queued or arriving next is decoded immediately.
    // Bumping generation here discarded that IDR and waited up to a GOP.
    pub fn hold_for_clean_idr(&self) {
        self.skip_until_idr.store(true, Ordering::Release);
        crate::diagnostics::step("b474_recovery", "HOLD_LAST_FRAME_WAIT_IDR");
    }
    pub fn begin_resync(&self) {
        if self.automatic_recovery(){
            // RTC is the sole producer. Coalesce loss reports before IDR admission.
            if self.recovery_waiting.swap(true,Ordering::AcqRel){return;}
            self.prepared_generation.store(u64::MAX,Ordering::Release);
            let next=self.generation.fetch_add(1,Ordering::AcqRel).wrapping_add(1);
            metrics::METRICS.resyncs.fetch_add(1,Ordering::Relaxed);
            crate::diagnostics::step("b445_recovery","PREPARE_REQUESTED");
            let _=self.commands.send(DecoderCommand::Prepare(next));
        }else{
            self.generation.fetch_add(1, Ordering::AcqRel);
            metrics::METRICS.resyncs.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Drop for VideoDecodeWorker {
    fn drop(&mut self) {
        self.generation.fetch_add(1,Ordering::AcqRel);
        let _ = self.commands.send(DecoderCommand::Stop);
    }
}

#[cfg(target_os = "vita")]
fn pin_decoder_thread() {
    let thread_id = unsafe { vitasdk_sys::sceKernelGetThreadId() };
    let result = unsafe {
        vitasdk_sys::sceKernelChangeThreadCpuAffinityMask(
            thread_id,
            vitasdk_sys::SCE_KERNEL_CPU_MASK_USER_2 as i32,
        )
    };
    if result < 0 {
        eprintln!("Failed to pin video decoder thread to user CPU 2: {result:#x}");
    }
    // RTC is already time-critical on USER_1. Do not raise it further.
    // Extreme optionally elevates the decoder on its existing USER_2 core,
    // not the renderer or audio workers; failure leaves OS defaults intact.
    if crate::settings::latency_mode()==2 {
        let priority=unsafe{sdl2::sys::SDL_SetThreadPriority(sdl2::sys::SDL_ThreadPriority::SDL_THREAD_PRIORITY_HIGH)};
        crate::diagnostics::step("decoder_priority",if priority==0{"HIGH_OK"}else{"HIGH_UNAVAILABLE"});
    }
}

fn run_decode_loop(
    access_units: Receiver<QueuedAccessUnit>,
    commands: Receiver<DecoderCommand>,
    generation: Arc<AtomicU64>,
    failed_generation:Arc<AtomicU64>,
    primed_generation:Arc<AtomicU64>,
    prepared_generation:Arc<AtomicU64>,
    fast_recovery:Arc<AtomicBool>,
    prepare_us:Arc<AtomicU64>,
    prepare_method:Arc<AtomicU64>,
    skip_until_idr:Arc<AtomicBool>,
    latest_result: Arc<Mutex<Option<DecodeResult>>>,
    result_ready: Arc<tokio::sync::Notify>,
    initial_decoder: HwVideoDecoder,
    config: DecoderConfig,
    direct_output: Arc<DirectVideoOutput>,
) {
    let mut au_enabled=initial_decoder.au_normalization_enabled();
    let mut decoder = Some(initial_decoder);
    // Always enabled for every Modern stream/profile. Only a runtime fault
    // can suspend speculative pulls for the current worker/session.
    let mut pull_allowed=true;
    crate::diagnostics::step("decoder_pull_mode","B451_RC2_ADAPTIVE30_DEPTH_DRAIN_HYBRID60");


    loop {
        select_biased! {
            recv(commands) -> command => match command {
                Ok(DecoderCommand::Reset) => {
                    decoder = None;
                    continue;
                }
                Ok(DecoderCommand::Prepare(g)) => {
                    if g!=generation.load(Ordering::Acquire){continue;}
                    let at=Instant::now();
                    let fast_enabled=fast_recovery.load(Ordering::Acquire)&&super::api_internal::enabled();
                    let fast=if fast_enabled && super::api_internal::enabled(){
                        decoder.take().and_then(|old|match catch_unwind(AssertUnwindSafe(||old.restart_in_place(config))){
                            Ok(Ok(fresh))=>{crate::diagnostics::step("b460_recovery","INSTANCE_REUSED");Some(fresh)},
                            Ok(Err(err))=>{eprintln!("B460 instance restart failed: {err:#}");crate::diagnostics::step("b460_recovery","INSTANCE_FAILED_FULL_FALLBACK");None},
                            Err(_)=>{crate::diagnostics::step("b460_recovery","INSTANCE_PANIC_FULL_FALLBACK");None}
                        })
                    }else{None};
                    let method=if fast.is_some(){1}else if fast_enabled{2}else{0};
                    let created=match fast{Some(fresh)=>Ok(fresh),None=>{decoder=None;HwVideoDecoder::new(config)}};
                    let elapsed=at.elapsed().as_micros() as u64;
                    prepare_us.store(elapsed,Ordering::Release);
                    prepare_method.store(method,Ordering::Release);
                    if g!=generation.load(Ordering::Acquire){continue;}
                    match created {
                        Ok(mut fresh)=>{
                            if !au_enabled{fresh.disable_au_normalization();}
                            decoder=Some(fresh);pull_allowed=true;
                            crate::diagnostics::decoder_prepare_info(true,g,elapsed);
                        }
                        Err(err)=>{
                            // Do not deadlock waiting for an acknowledgement: existing
                            // clean-IDR recreation is the automatic error recovery path.
                            // Preserve native lease/poison checks in HwVideoDecoder::new.
                            eprintln!("B445 early codec preparation failed: {err:#}");
                            crate::diagnostics::decoder_prepare_info(false,g,elapsed);
                        }
                    }
                    prepared_generation.store(g,Ordering::Release);
                    result_ready.notify_one();
                    continue;
                }
                Ok(DecoderCommand::Stop) | Err(_) => break,
            },
            recv(access_units) -> access_unit => {
                let Ok(access_unit) = access_unit else { break };
                let mut batch=vec![access_unit];
                while batch.len()<MAX_PENDING_ACCESS_UNITS{
                    match access_units.try_recv(){Ok(next)=>batch.push(next),Err(_)=>break}
                }
                let current=generation.load(Ordering::Acquire);
                if skip_until_idr.load(Ordering::Acquire){
                    if let Some(i)=batch.iter().position(|au|au.clean_idr&&au.generation==current){
                        if i>0{
                            metrics::METRICS.skipped.fetch_add(i as u64,Ordering::Relaxed);
                            crate::diagnostics::idr_catchup(i as u64);
                            batch.drain(..i);
                        }
                        skip_until_idr.store(false,Ordering::Release);
                    }else{
                        metrics::METRICS.skipped.fetch_add(batch.len() as u64,Ordering::Relaxed);
                        continue;
                    }
                }
                let flags:Vec<bool>=batch.iter().map(|au|au.clean_idr&&au.generation==current).collect();
                let start=super::timing::idr_catchup_start(&flags);
                if start>0{
                    metrics::METRICS.skipped.fetch_add(start as u64,Ordering::Relaxed);
                    crate::diagnostics::idr_catchup(start as u64);
                    batch.drain(..start);
                }
                let n=batch.len();
                for (i,access_unit) in batch.into_iter().enumerate(){
                    let extra=n-1-i;
                    metrics::QUEUE_DEPTH.store(access_units.len().saturating_add(extra) as u64,Ordering::Relaxed);
                    decode_queued_access_unit(
                        &mut decoder,
                        &mut au_enabled,
                        config,
                        &generation,
                        &failed_generation,
                        &primed_generation,
                        &latest_result,
                        &result_ready,
                        access_unit,
                        &direct_output,
                        &access_units,
                        &mut pull_allowed,
                        extra,
                    );
                }
            }
        }
    }
}

fn decode_queued_access_unit(
    decoder: &mut Option<HwVideoDecoder>,
    au_enabled:&mut bool,
    config: DecoderConfig,
    generation: &AtomicU64,
    failed_generation:&AtomicU64,
    primed_generation:&AtomicU64,
    latest_result: &Mutex<Option<DecodeResult>>,
    result_ready: &tokio::sync::Notify,
    mut access_unit: QueuedAccessUnit,
    direct_output: &DirectVideoOutput,
    access_units:&Receiver<QueuedAccessUnit>,
    pull_allowed:&mut bool,
    extra_queued:usize,
) {
    let remaining=access_units.len().saturating_add(extra_queued);
    if access_unit.generation != generation.load(Ordering::Acquire) || (!access_unit.home&&failed_generation.load(Ordering::Acquire)==access_unit.generation) {
        return;
    }

    // Wait before reserving a renderer texture, never while holding its lock.
    // Recheck generation after sleeping so reset/stop does not submit stale AUs.
    let pace_started=Instant::now();
    let wait=if access_unit.home{
        decoder.as_mut().filter(|d|!d.generation_changed(access_unit.generation)).map_or(0,|d|d.home_feed_wait_us(access_unit.feed_period_us,remaining,access_unit.queued_at.elapsed().as_micros() as u64,access_unit.source_duration_us,access_unit.clean_idr))
    }else{
        decoder.as_mut().filter(|d|!d.generation_changed(access_unit.generation)).map_or(0,|d|d.feed_wait_us(access_unit.feed_period_us,remaining,access_unit.queued_at.elapsed().as_micros() as u64,access_unit.clean_idr))
    };
    if wait>0{std::thread::sleep(std::time::Duration::from_micros(wait));}
    let paced_wait_us=if wait>0{pace_started.elapsed().as_micros() as u64}else{0};
    if access_unit.generation!=generation.load(Ordering::Acquire){return;}
    let dequeued_at=Instant::now();
    let texture_started_at=Instant::now();
    let wait_ms=crate::streaming::policy::experimental_texture_wait_ms(crate::settings::latency_mode(),dequeued_at.saturating_duration_since(access_unit.queued_at).as_micros() as u64,remaining,access_unit.source_duration_us);
    let Some(direct_target) = direct_output.lock_decode_target(wait_ms) else {
        // Do not decode until the renderer has registered its three GXM textures. There is no
        // legacy output buffer to copy from anymore.
        metrics::METRICS.skipped.fetch_add(1, Ordering::Relaxed);
        if !access_unit.home&&access_unit.generation==generation.load(Ordering::Acquire){
            failed_generation.store(access_unit.generation,Ordering::Release);
            crate::diagnostics::step("b394_texture_gap","AU_NOT_SUBMITTED_WAIT_CLEAN_IDR");
            result_ready.notify_one();
        }
        return;
    };
    let texture_acquired_at=Instant::now();
    if access_unit.generation != generation.load(Ordering::Acquire) {return;}
    // Only recreate for real resync, not for speculative latency recovery.
    if access_unit.clean_idr &&
        decoder.as_ref().is_some_and(|d|d.generation_changed(access_unit.generation)){
        crate::diagnostics::step("decoder_restart","CLEAN_IDR_RESYNC");
        *decoder=None;
    }
    if decoder.is_none() {
        if !access_unit.clean_idr {return;}
        match HwVideoDecoder::new(config) {
            Ok(mut new_decoder) => {
                if !*au_enabled{new_decoder.disable_au_normalization();}
                *decoder=Some(new_decoder);
            },
            Err(error) => {
                publish_result(
                    latest_result,
                    result_ready,
                    Err(format!("failed to recreate H264 decoder: {error:#}")),
                );
                return;
            }
        }
    }

    // Measure the hardware call and contain an unexpected decoder panic inside its worker.
    let stages=crate::streaming::hud::DecodeStages {queue_us:dequeued_at.saturating_duration_since(access_unit.queued_at).as_micros() as u64,texture_us:texture_acquired_at.saturating_duration_since(texture_started_at).as_micros() as u64,decode_us:0,feed_cadence:match access_unit.feed_period_us{16_667=>60,33_333=>30,_=>0},..Default::default()};
    let timing=FrameTiming{enqueued:access_unit.queued_at,stages,generation:access_unit.generation};
    let decode_result=catch_unwind(AssertUnwindSafe(||decoder.as_mut().expect("decoder recreated above").decode(&mut access_unit.data,direct_target.target(),timing,access_unit.rtp_timestamp,access_unit.source_duration_us,access_unit.nal_mask,access_unit.feed_period_us,paced_wait_us)));
    let decode_finished_at=Instant::now();
    if access_unit.generation != generation.load(Ordering::Acquire) {
        return;
    }

    match decode_result {
        Ok(Ok(Some(timing))) if timing.generation==generation.load(Ordering::Acquire) => {
            primed_generation.store(timing.generation,Ordering::Release);
            metrics::METRICS.decode_us.store(timing.stages.decode_us,Ordering::Relaxed);
            metrics::METRICS.decoded.fetch_add(1, Ordering::Relaxed);
            let frame = direct_target.publish(decode_finished_at,timing.enqueued,timing.stages);
            metrics::METRICS.pipeline_age_us.store(
                if timing.stages.verified{timing.enqueued.elapsed().as_micros() as u64}else{0},
                Ordering::Relaxed,
            );
            publish_result(
                latest_result,
                result_ready,
                Ok(frame),
            );
        }
        Ok(Ok(_)) => {drop(direct_target);}
        Ok(Err(error)) => {
            if *au_enabled{*au_enabled=false;crate::diagnostics::step("au_normalization","DISABLED_AFTER_DECODE_ERROR_WAIT_CLEAN_IDR");}
            *decoder = None;
            publish_result(latest_result, result_ready, Err(error.to_string()));
            return;
        }
        Err(_) => {
            if *au_enabled{*au_enabled=false;crate::diagnostics::step("au_normalization","DISABLED_AFTER_PANIC_WAIT_CLEAN_IDR");}
            eprintln!("H264 decoder panicked; recreating decoder on next frame");
            *decoder = None;
            publish_result(
                latest_result,
                result_ready,
                Err("H264 decoder panicked and was restarted".to_owned()),
            );
            return;
        }
    }
    // Publish the ordinary result FIRST. Do not hold its texture or overwrite
    // a pending image during a speculative empty call. Real AUs have priority.
    if !*pull_allowed{return;}
    let Some(d)=decoder.as_mut()else{return;};
    if d.generation_changed(access_unit.generation){return;}
    use super::timing::pull_budget;
    let period=access_unit.feed_period_us;
    let age=||access_unit.queued_at.elapsed().as_micros() as u64;
    let Some((delay,probe))=d.pull_plan(period,access_unit.source_duration_us,age(),access_unit.home,access_units.len())else{return;};
    if !pull_budget(period,age(),access_units.len(),delay){d.rc30_skip(period,0);d.pull_skipped(probe);return;}
    let wait_started=Instant::now();
    if probe{
        // Cancel long speculative waits as soon as real input arrives. No spin.
        loop{
            let left=delay.saturating_sub(wait_started.elapsed().as_micros() as u64);
            if left==0{break;}
            if access_unit.generation!=generation.load(Ordering::Acquire)||!pull_budget(period,age(),access_units.len(),left){d.rc30_skip(period,0);d.pull_skipped(true);return;}
            std::thread::sleep(std::time::Duration::from_micros(left.min(2_000)));
        }
    }else if delay>0{std::thread::sleep(std::time::Duration::from_micros(delay));}
    let actual_wait=wait_started.elapsed().as_micros() as u64;
    if access_unit.generation!=generation.load(Ordering::Acquire)||!pull_budget(period,age(),access_units.len(),0){d.rc30_skip(period,0);d.pull_skipped(probe);return;}
    // Only speculative 30fps probes: let any already-published picture be
    // claimed before producing another. No change to proven 60fps pulls.
    if (probe||(super::api_internal::enabled()&&period==16667))&&latest_result.try_lock().map_or(true,|slot|slot.is_some()){
        // Only 30fps depth recovery gets one bounded opportunity for the
        // renderer to claim the ordinary picture. Never hold a texture here.
        if d.rc30_recovering(period)&&access_unit.generation==generation.load(Ordering::Acquire)&&pull_budget(period,age(),access_units.len(),1000){
            std::thread::sleep(std::time::Duration::from_micros(1000));
            if latest_result.try_lock().map_or(true,|slot|slot.is_some()){d.rc30_skip(period,1);d.pull_output_busy();return;}
        }else{d.rc30_skip(period,1);d.pull_output_busy();return;}
    }
    if period==33333&&d.rc_active()&&(access_unit.generation!=generation.load(Ordering::Acquire)||!pull_budget(period,age(),access_units.len(),0)){d.rc30_skip(period,0);d.pull_skipped(probe);return;}
    let Some(target)=direct_output.try_lock_pull_target()else{d.rc30_skip(period,2);d.pull_skipped(probe);return;};
    if access_unit.generation!=generation.load(Ordering::Acquire)||!access_units.is_empty(){d.rc30_skip(period,3);d.pull_skipped(probe);return;}
    let pulled=catch_unwind(AssertUnwindSafe(||d.pull(target.target(),access_unit.generation,probe,delay,actual_wait,period)));
    match pulled{
        Ok(Ok(Some(t))) if t.generation==generation.load(Ordering::Acquire)=>{
            let done=Instant::now();metrics::METRICS.decoded.fetch_add(1,Ordering::Relaxed);
            let frame=target.publish(done,t.enqueued,t.stages);
            metrics::METRICS.pipeline_age_us.store(t.enqueued.elapsed().as_micros() as u64,Ordering::Relaxed);
            publish_result(latest_result,result_ready,Ok(frame));
        }
        Ok(Ok(_))=>{},
        Ok(Err(err))=>{*pull_allowed=false;crate::diagnostics::step("decoder_pull_mode","DISABLED_AFTER_ERROR_WAIT_CLEAN_IDR");*decoder=None;publish_result(latest_result,result_ready,Err(format!("AVCDEC pull failed; wait for clean IDR: {err:#}")));},
        Err(_)=>{*pull_allowed=false;crate::diagnostics::step("decoder_pull_mode","DISABLED_AFTER_PANIC");*decoder=None;publish_result(latest_result,result_ready,Err("AVCDEC experimental pull panicked; wait for clean IDR".into()));}
    }
}

fn publish_result(
    slot: &Mutex<Option<DecodeResult>>,
    result_ready: &tokio::sync::Notify,
    result: DecodeResult,
) {
    if let Ok(mut latest) = slot.lock()
        && latest.replace(result).is_some()
    {
        metrics::METRICS.replaced.fetch_add(1, Ordering::Relaxed);
    }
    result_ready.notify_one();
}
