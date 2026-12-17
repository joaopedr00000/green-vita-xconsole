use crate::streaming::video::{STREAM_HEIGHT, STREAM_WIDTH, VideoDecodeWorker};
use bytes::Bytes;
use h264_reader::annexb::AnnexBReader;
use h264_reader::nal::sps::{SeqParameterSet, PicOrderCntType};
use h264_reader::nal::{Nal, RefNal, UnitType};
use h264_reader::push::NalInterest;
use rtc::rtp::Packet;
use rtc::rtp::codec::h264::H264Packet;
use rtc::rtp::codec::opus::OpusPacket;
use rtc::rtp::packetizer::Depacketizer;
use rtc_media::io::sample_builder::SampleBuilder;
use std::sync::atomic::Ordering;
use std::time::Instant;

const MAX_PENDING_AUDIO_PACKETS: usize = 32;
// Allow brief cross-frame reordering while RTCP NACK asks for missing RTP.
// Bounded to roughly two frames so Vita latency stays low.
const DEFAULT_VIDEO_REORDER_GRACE: std::time::Duration = std::time::Duration::from_millis(32);
const MAX_HELD_FUTURE_PACKETS: usize = 48;
const MAX_H264_ACCESS_UNIT_BYTES: usize = 2 * 1024 * 1024;
const VIDEO_RTP_CLOCK_RATE: u32 = 90_000;
const AUDIO_MAX_LATE_PACKETS: u16 = 32;
const LOW_FPS_DAMAGE_LIMIT: u8 = 8;
const HIGH_FPS_DAMAGE_LIMIT: u8 = 3;

#[derive(Default)]
pub(super) struct VideoSampleStats {
    pub dropped: u32,
    // Actual incomplete/invalid RTP assemblies, not dependent AUs suppressed during recovery.
    pub network_damaged:u32,
    pub queue_rejected:u32,
    pub source_frame_duration_us: Option<u64>,
    pub encoded_resolution: Option<(u32, u32)>,
}

impl VideoSampleStats {
    fn merge(&mut self, other: Self) {
        self.dropped = self.dropped.saturating_add(other.dropped);
        self.network_damaged=self.network_damaged.saturating_add(other.network_damaged);
        self.queue_rejected=self.queue_rejected.saturating_add(other.queue_rejected);
        if other.source_frame_duration_us.is_some() {
            self.source_frame_duration_us = other.source_frame_duration_us;
        }
        if other.encoded_resolution.is_some() {
            self.encoded_resolution = other.encoded_resolution;
        }
    }
}

pub(super) struct AudioRtp {
    samples: SampleBuilder<OpusPacket>,
    payload_type: u8,
}

impl AudioRtp {
    pub(super) fn new(sample_rate: u32, payload_type: u8) -> Self {
        Self {
            samples: SampleBuilder::new(AUDIO_MAX_LATE_PACKETS, OpusPacket, sample_rate)
                .with_max_time_delay(std::time::Duration::from_millis(80)),
            payload_type,
        }
    }

    pub(super) fn receive(&mut self, packet: Packet, audio_packets: &mut Vec<crate::streaming::audio::AudioPacket>) {
        if packet.header.payload_type != self.payload_type {
            return;
        }

        self.samples.push(packet);
        while audio_packets.len() < MAX_PENDING_AUDIO_PACKETS {
            let Some(sample) = self.samples.pop() else {
                break;
            };
            audio_packets.push(crate::streaming::audio::AudioPacket{data:sample.data,timestamp:sample.packet_timestamp,missing:sample.prev_dropped_packets.saturating_sub(sample.prev_padding_packets),assembled_at:Instant::now()});
        }
    }
}

pub(super) struct VideoRtp {
    depacketizer: H264Packet,
    pending: Option<PendingVideoFrame>,
    next_sequence: Option<u16>,
    last_frame_timestamp: Option<u32>,
    source_frame_duration_us: Option<u64>,
    damage_score: u8,
    cadence:crate::streaming::video::timing::Cadence,
    feed_cadence:crate::streaming::video::timing::FeedCadence,
    needs_clean_idr:bool, startup_skipped:u64,
    accepted_size:Option<(u32,u32)>,
    queue_recovery:crate::streaming::video::timing::QueueRecovery,
    last_overflow_log:Option<Instant>,overflow_count:u64,
    stream_too_large: bool,
    max_width:u32,max_height:u32,strict_rejected:bool,
    reported_size:Option<(u32,u32)>,
    waiting_for_keyframe: bool,
    held_future: Vec<Packet>,
    reorder_grace: std::time::Duration,
}

struct PendingVideoFrame {
    timestamp: u32,
    first_packet_at: Instant,
    packets: Vec<Packet>,
}

enum FrameAssembly {
    Pending,
    Complete { data: Bytes, marker_sequence: u16 },
    Invalid,
}

impl PendingVideoFrame {
    fn new(packet: Packet) -> Self {
        Self {
            timestamp: packet.header.timestamp,
            first_packet_at: Instant::now(),
            packets: vec![packet],
        }
    }

    fn insert(&mut self, packet: Packet) {
        if !self
            .packets
            .iter()
            .any(|existing| existing.header.sequence_number == packet.header.sequence_number)
        {
            self.packets.push(packet);
        }
    }

    fn marker_sequence(&self) -> Option<u16> {
        self.packets
            .iter()
            .find(|packet| packet.header.marker)
            .map(|packet| packet.header.sequence_number)
    }

    fn assemble(
        &self,
        depacketizer: &mut H264Packet,
        expected_sequence: Option<u16>,
        strict:bool,
    ) -> FrameAssembly {
        let Some(marker_sequence) = self.marker_sequence() else {
            return FrameAssembly::Pending;
        };
        let mut packets = self.packets.iter().collect::<Vec<_>>();
        packets.sort_unstable_by_key(|packet| {
            std::cmp::Reverse(marker_sequence.wrapping_sub(packet.header.sequence_number))
        });
        let Some(first) = packets.first() else {
            return FrameAssembly::Pending;
        };
        if expected_sequence.is_some_and(|expected| first.header.sequence_number != expected)
            || !depacketizer.is_partition_head(&first.payload)
        {
            return FrameAssembly::Pending;
        }
        if packets.windows(2).any(|pair| {
            pair[1].header.sequence_number != pair[0].header.sequence_number.wrapping_add(1)
        }) {
            return FrameAssembly::Pending;
        }

        *depacketizer = H264Packet::default();
        let mut data = Vec::new();
        let mut fragments=crate::streaming::policy::FuIntegrity::default();
        for packet in packets {
            if strict&&!fragments.observe(&packet.payload){*depacketizer=H264Packet::default();return FrameAssembly::Invalid;}
            let Ok(nalu) = depacketizer.depacketize(&packet.payload) else {
                *depacketizer = H264Packet::default();
                return FrameAssembly::Invalid;
            };
            data.extend_from_slice(&nalu);
            if data.len() > MAX_H264_ACCESS_UNIT_BYTES {
                *depacketizer = H264Packet::default();
                return FrameAssembly::Invalid;
            }
        }
        *depacketizer = H264Packet::default();
        if strict&&!fragments.complete(){return FrameAssembly::Invalid;}
        FrameAssembly::Complete {
            data: Bytes::from(data),
            marker_sequence,
        }
    }
}

impl VideoRtp {
    pub(super) fn new(max_width:u32,max_height:u32) -> Self {
        Self {
            depacketizer: H264Packet::default(),
            pending: None,
            next_sequence: None,
            last_frame_timestamp: None,
            source_frame_duration_us: None,
            damage_score: 0,
            cadence:Default::default(),feed_cadence:Default::default(),needs_clean_idr:true,startup_skipped:0,accepted_size:None,
            queue_recovery:Default::default(),last_overflow_log:None,overflow_count:0,
            stream_too_large: false,
            max_width,max_height,strict_rejected:false,reported_size:None,
            waiting_for_keyframe: false,
            held_future: Vec::new(),
            reorder_grace: DEFAULT_VIDEO_REORDER_GRACE,
        }
    }

    /// Clamp user profile + measured jitter to avoid unsafe zero-delay H264 reordering.
    pub(super) fn set_reorder_grace_ms(&mut self, delay_ms: u64) {
        self.reorder_grace = std::time::Duration::from_millis(delay_ms.clamp(8, 80));
    }

    pub(super) fn strict_size_rejected(&self)->bool{self.strict_rejected}
    pub(super) fn waiting_for_keyframe(&self) -> bool {
        self.waiting_for_keyframe||self.queue_recovery.waiting()||self.needs_clean_idr
    }

    pub(super) fn wait_for_keyframe(&mut self) {
        self.needs_clean_idr=true;
        self.queue_recovery.clear();
        self.waiting_for_keyframe = true;
    }

    /// Keep a small frame lookahead when a newer timestamp arrives before
    /// the old frame's missing RTP packet. NACK then has one brief chance to
    /// repair it instead of us immediately discarding the whole frame.
    pub(super) fn receive(
        &mut self,
        worker: &VideoDecodeWorker,
        packet: Packet,
        keyframe_requested: &mut bool,
    ) -> VideoSampleStats {
        let mut combined = VideoSampleStats::default();
        if let Some(pending) = &self.pending
            && pending.timestamp != packet.header.timestamp
            && timestamp_is_newer(packet.header.timestamp, pending.timestamp) {
            if pending.first_packet_at.elapsed() < self.reorder_grace
                && self.held_future.len() < MAX_HELD_FUTURE_PACKETS
                && self.held_future.first().is_none_or(|item|
                    item.header.timestamp == packet.header.timestamp)
            {
                self.held_future.push(packet);
                return combined;
            }
            // The wait expired or the next frame has started. Handle buffered
            // RTP in arrival order before the newest timestamp.
            let buffered = std::mem::take(&mut self.held_future);
            for item in buffered {
                combined.merge(self.receive_one(worker, item, keyframe_requested));
            }
        }
        combined.merge(self.receive_one(worker, packet, keyframe_requested));
        if !self.held_future.is_empty()
            && self.pending.as_ref().is_none_or(|pending|
                pending.timestamp == self.held_future[0].header.timestamp)
        {
            let buffered = std::mem::take(&mut self.held_future);
            for item in buffered {
                combined.merge(self.receive_one(worker, item, keyframe_requested));
            }
        }
        combined
    }

    pub(super) fn expire_held(&mut self,worker:&VideoDecodeWorker,keyframe_requested:&mut bool)->VideoSampleStats{
        let mut stats=VideoSampleStats::default();
        if !self.held_future.is_empty()&&self.pending.as_ref().is_none_or(|p|p.first_packet_at.elapsed()>=self.reorder_grace){
            let buffered=std::mem::take(&mut self.held_future);
            for packet in buffered{stats.merge(self.receive_one(worker,packet,keyframe_requested));}
        }
        stats
    }
    fn receive_one(
        &mut self,
        worker: &VideoDecodeWorker,
        packet: Packet,
        keyframe_requested: &mut bool,
    ) -> VideoSampleStats {
        let mut stats = VideoSampleStats::default();
        let mut frame_was_damaged = false;
        if packet.payload.is_empty() {
            if self.next_sequence == Some(packet.header.sequence_number) {
                self.next_sequence = Some(packet.header.sequence_number.wrapping_add(1));
            }
            return stats;
        }

        let packet_timestamp = packet.header.timestamp;
        if let Some(pending) = &self.pending
            && pending.timestamp != packet_timestamp
        {
            if !timestamp_is_newer(packet_timestamp, pending.timestamp) {
                return stats;
            }
            if let Some(incomplete) = self.pending.take() {
                self.next_sequence = incomplete
                    .marker_sequence()
                    .map(|sequence| sequence.wrapping_add(1));
                self.depacketizer = H264Packet::default();
                *keyframe_requested = true;
                self.record_damage(worker);
                frame_was_damaged = true;
                stats.network_damaged=stats.network_damaged.saturating_add(1);
                stats.dropped = stats.dropped.saturating_add(1);
            }
        }
        if self.pending.is_none() {
            if self
                .last_frame_timestamp
                .is_some_and(|last| !timestamp_is_newer(packet_timestamp, last))
            {
                return stats;
            }
            self.pending = Some(PendingVideoFrame::new(packet));
        } else if let Some(pending) = &mut self.pending {
            pending.insert(packet);
        }

        let assembly = self
            .pending
            .as_ref()
            .map(|pending| pending.assemble(&mut self.depacketizer, self.next_sequence,worker.integrity_enabled()));
        let Some(assembly) = assembly else {
            return stats;
        };
        let (data, marker_sequence) = match assembly {
            FrameAssembly::Pending => return stats,
            FrameAssembly::Invalid => {
                self.pending = None;
                self.next_sequence = None;
                *keyframe_requested = true;
                self.record_damage(worker);
                stats.network_damaged=stats.network_damaged.saturating_add(1);
                stats.dropped = stats.dropped.saturating_add(1);
                return stats;
            }
            FrameAssembly::Complete {
                data,
                marker_sequence,
            } => (data, marker_sequence),
        };
        let completed = self.pending.take().expect("assembled pending video frame");
        // Record both average and worst-case RTP assembly time for the stream HUD.
        let assembly_us = completed.first_packet_at.elapsed().as_micros() as u64;
        crate::streaming::video::metrics::METRICS
            .rtp_assembly_sum_us
            .fetch_add(assembly_us, Ordering::Relaxed);
        crate::streaming::video::metrics::METRICS
            .rtp_assembly_count
            .fetch_add(1, Ordering::Relaxed);
        crate::streaming::video::metrics::METRICS
            .rtp_assembly_max_us
            .fetch_max(assembly_us, Ordering::Relaxed);
        self.next_sequence = Some(marker_sequence.wrapping_add(1));
        stats.source_frame_duration_us = self.last_frame_timestamp.map(|previous| {
            u64::from(completed.timestamp.wrapping_sub(previous)) * 1_000_000
                / u64::from(VIDEO_RTP_CLOCK_RATE)
        });
        if let Some(duration) = stats.source_frame_duration_us.filter(|d|(8_000..=100_000).contains(d)) {
            if let Some((old,new))=self.cadence.observe(duration){crate::diagnostics::cadence_change(old,new);}
            self.source_frame_duration_us = Some(
                self.source_frame_duration_us
                    .map(|average| (average * 7 + duration) / 8)
                    .unwrap_or(duration),
            );
        }
        self.last_frame_timestamp = Some(completed.timestamp);

        let unit = inspect_h264_access_unit(&data);
        stats.encoded_resolution = unit.resolution;
        if let Some((w,h))=unit.resolution{if self.reported_size!=Some((w,h)){
            self.reported_size=Some((w,h));
            crate::diagnostics::decoder_negotiated_info(w,h,unit.has_pps);
        }}
        let sample_too_large = unit.resolution.is_some_and(|(width,height)|width>self.max_width||height>self.max_height);
        if self.strict_rejected{return stats;}
        if sample_too_large&&(self.max_width<STREAM_WIDTH||self.max_height<STREAM_HEIGHT){
            self.strict_rejected=true;
            crate::diagnostics::step("b467_native_probe","OVERSIZE_SPS_STRICT_STOP_REMOVE_MARKER");
            return stats;
        }
        if sample_too_large {
            eprintln!(
                "Dropping H264 access unit larger than decoder: {:?} > {}x{}",
                unit.resolution, self.max_width, self.max_height
            );
            self.stream_too_large = true;
            // Flush queued decoder work once, then wait for a compatible IDR instead of feeding
            // frames that the Vita hardware cannot decode.
            *keyframe_requested = true;
            if !self.waiting_for_keyframe {
                worker.begin_resync();
            }
            self.waiting_for_keyframe = true;
            self.needs_clean_idr=true;
            stats.dropped = stats.dropped.saturating_add(1);
            return stats;
        }
        if self.stream_too_large {
            if unit.resolution.is_none() || !unit.has_idr {
                *keyframe_requested = true;
                self.waiting_for_keyframe = true;
                stats.dropped = stats.dropped.saturating_add(1);
                return stats;
            }
            self.stream_too_large = false;
        }
        let clean_idr=unit.has_idr&&unit.has_pps&&unit.resolution.is_some_and(|(w,h)|w>0&&h>0&&w<=self.max_width&&h<=self.max_height);
        let changed=unit.resolution.is_some_and(|s|self.accepted_size.is_some_and(|old|old!=s));
        if changed&&!clean_idr{self.needs_clean_idr=true;}
        if self.needs_clean_idr&&!clean_idr{
            self.startup_skipped=self.startup_skipped.saturating_add(1);
            stats.dropped=stats.dropped.saturating_add(1);
            *keyframe_requested=true;
            return stats;
        }
        if (self.waiting_for_keyframe&&!unit.has_idr)||!self.queue_recovery.accepts(unit.has_idr){
            *keyframe_requested=true;
            stats.dropped=stats.dropped.saturating_add(1);
            return stats;
        }
        let period=self.cadence.period(self.source_frame_duration_us);
        let (feed_period_us,changed)=self.feed_cadence.observe(stats.source_frame_duration_us);
        if changed{crate::diagnostics::step("decoder_feed_cadence",if feed_period_us==33_333{"30_FPS"}else{"60_FPS"});}
        if !worker.recovery_accepts(clean_idr){
            // Preserve cadence observation, but never misclassify a deliberate
            // recovery gate as queue overflow or submit a dependent AU.
            self.waiting_for_keyframe=true;self.needs_clean_idr=true;
            stats.dropped=stats.dropped.saturating_add(1);
            *keyframe_requested=true;
            if clean_idr{crate::diagnostics::step("b445_recovery","IDR_BEFORE_PREPARED_REQUEST_NEXT");}
            return stats;
        }
        if !worker.submit_access_unit(data.to_vec(),period,clean_idr,completed.timestamp,unit.nal_mask,unit.resolution,feed_period_us) {
            // Public: drain accepted prefix. Internal: prepare once and await clean IDR.
            // A saturated queue is not an AVCDEC error.
            stats.queue_rejected=stats.queue_rejected.saturating_add(1);
            let first=self.queue_recovery.rejected();
            if worker.automatic_recovery(){
                worker.begin_resync();self.waiting_for_keyframe=true;self.needs_clean_idr=true;
            }
            self.overflow_count=self.overflow_count.saturating_add(1);
            let now=Instant::now();
            if self.last_overflow_log.is_none_or(|last|now.saturating_duration_since(last)>=std::time::Duration::from_secs(1)){
                crate::diagnostics::step("decoder_queue",if worker.automatic_recovery(){"FULL_PREPARE_WAIT_CLEAN_IDR"}else{"FULL_WAIT_IDR_NO_RESET"});
                self.last_overflow_log=Some(now);
            }
            if first||unit.has_idr{*keyframe_requested=true;}
            stats.dropped=stats.dropped.saturating_add(1);
            return stats;
        }
        if let Some((w,h))=unit.resolution{
            if clean_idr{self.accepted_size=Some((w,h));}
            inspect_decoder_sps(&data);
            if unit.has_idr{crate::diagnostics::decoder_negotiated_info(w,h,unit.has_pps);}
        }
        if self.queue_recovery.accepted(unit.has_idr){
            if worker.automatic_recovery(){crate::diagnostics::decoder_queue_recovered_after_prepare(self.overflow_count);}else{crate::diagnostics::decoder_queue_recovered(self.overflow_count);}
            self.overflow_count=0;
        }
        if self.waiting_for_keyframe{
            self.waiting_for_keyframe=false;
            self.damage_score=0;
        }else if !frame_was_damaged{
            self.damage_score=self.damage_score.saturating_sub(1);
        }
        if self.needs_clean_idr{
            self.needs_clean_idr=false;
            crate::diagnostics::decoder_clean_start(self.startup_skipped,period.unwrap_or(0));
            self.startup_skipped=0;
        }
        stats
    }

    fn record_damage(&mut self, worker: &VideoDecodeWorker) {
        if self.waiting_for_keyframe() {
            return;
        }

        // Cloud test: a permanently incomplete AU might carry a reference,
        // so do not continue dependent pictures on an uncertain chain.
        // No added reorder wait. The previous good image remains displayed.
        if worker.integrity_enabled(){
            worker.begin_resync();self.waiting_for_keyframe=true;self.needs_clean_idr=true;self.damage_score=0;
            crate::diagnostics::step("b394_reference_loss","INCOMPLETE_OR_INVALID_AU_WAIT_CLEAN_IDR");
            return;
        }
        self.damage_score = self.damage_score.saturating_add(1);
        let source_fps = self
            .source_frame_duration_us
            .filter(|duration| *duration > 0)
            .map(|duration| 1_000_000 / duration)
            .unwrap_or(30);
        let damage_limit = if source_fps <= 30 {
            LOW_FPS_DAMAGE_LIMIT
        } else if source_fps >= 60 {
            HIGH_FPS_DAMAGE_LIMIT
        } else {
            LOW_FPS_DAMAGE_LIMIT
                - (((source_fps - 30) * u64::from(LOW_FPS_DAMAGE_LIMIT - HIGH_FPS_DAMAGE_LIMIT)
                    + 29)
                    / 30) as u8
        };
        if self.damage_score < damage_limit {
            return;
        }

        worker.begin_resync();
        self.waiting_for_keyframe = true;
        self.needs_clean_idr=true;
        self.damage_score = 0;
    }
}

fn timestamp_is_newer(candidate: u32, reference: u32) -> bool {
    let distance = candidate.wrapping_sub(reference);
    distance != 0 && distance < (1 << 31)
}

struct AccessUnitInfo {
    has_idr: bool,
    has_pps:bool,
    nal_mask:u32,
    resolution: Option<(u32, u32)>,
}

fn inspect_h264_access_unit(data: &[u8]) -> AccessUnitInfo {
    let mut info = AccessUnitInfo {
        has_idr: false,
        has_pps:false,
        nal_mask:0,
        resolution: None,
    };
    let mut reader = AnnexBReader::accumulate(|nal: RefNal<'_>| {
        let Ok(header) = nal.header() else {
            return NalInterest::Ignore;
        };
        let kind=header.nal_unit_type();info.nal_mask|=1u32<<kind.id();
        match kind {
            UnitType::SliceLayerWithoutPartitioningIdr => {
                info.has_idr = true;
                NalInterest::Ignore
            }
            UnitType::PicParameterSet => { info.has_pps=true; NalInterest::Ignore }
            UnitType::SeqParameterSet => {
                if nal.is_complete() {
                    info.resolution = SeqParameterSet::from_bits(nal.rbsp_bits())
                        .and_then(|sps| sps.pixel_dimensions())
                        .ok();
                }
                NalInterest::Buffer
            }
            _ => NalInterest::Ignore,
        }
    });
    reader.push(data);
    reader.reset();
    info
}

fn start_code(data:&[u8],from:usize)->Option<(usize,usize)>{
    let mut i=from;
    while i+3<=data.len(){
        if data[i..].starts_with(&[0,0,0,1]){return Some((i,i+4));}
        if data[i..].starts_with(&[0,0,1]){return Some((i,i+3));}
        i+=1;
    }None
}
fn inspect_decoder_sps(data:&[u8]){
    let Some((_,mut start))=start_code(data,0) else{return;};
    loop{
        let next=start_code(data,start);
        let end=next.map_or(data.len(),|v|v.0);
        let mut nal_end=end;
        while nal_end>start && data[nal_end-1]==0{nal_end-=1;}
        let n=&data[start..nal_end];
        if n.first().is_some_and(|b|b&0x9f==7) && n.len()>=5 && n.len()<=4096 {
            if let Ok(sps)=SeqParameterSet::from_bits(RefNal::new(n,&[],true).rbsp_bits()){
                let restriction=sps.vui_parameters.as_ref().and_then(|v|v.bitstream_restrictions.as_ref())
                    .map(|r|(r.max_num_reorder_frames,r.max_dec_frame_buffering));
                let poc2=matches!(&sps.pic_order_cnt,PicOrderCntType::TypeTwo);
                crate::diagnostics::decoder_sps_info(n[1],n[2],n[3],sps.max_num_ref_frames,restriction,poc2,false);
            }
        }
        match next{Some((_,s))=>start=s,None=>break}
    }
}
