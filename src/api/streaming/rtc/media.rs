use crate::api::streaming::rtc::rtp;
use crate::api::streaming::rtc::bitrate::AdaptiveBitrate;
use crate::settings::{StreamProfile, active_stream_profile};
use crate::streaming::video::{DecodedFrame, DecoderConfig, DirectVideoOutput, VideoDecodeWorker};
use anyhow::Result;
use rtc::media_stream::MediaStreamTrackId;
use rtc::peer_connection::RTCPeerConnection;
use rtc::rtp::Packet;
use rtc::rtp_transceiver::RTCRtpReceiverId;
use std::sync::Arc;
use std::time::{Duration, Instant};

const STREAM_STATS_INTERVAL: Duration = Duration::from_secs(1);
const NACK_MAX_GAP: u16 = 48;
const NACK_MAX_PENDING: usize = 64;
const NACK_REPORT_LIMIT: usize = 24;
const NACK_INTERVAL: Duration = Duration::from_millis(35);
const NACK_EXPIRY: Duration = Duration::from_millis(180);

#[derive(Default)]
struct VideoStats {
    dropped: u64,
    decode_errors: u64,
    rx_payload_bytes: u64,
    nack_requests: u64,
    nack_packets: u64,
    detected_sequence_gaps: u64,
    recovered_or_late_packets: u64,
    last_sample_duration_us: Option<u64>,
    encoded_resolution: Option<(u32, u32)>,
}

pub(crate) struct VideoReceiver {
    home:bool,
    home_last_pressure:Option<Instant>,
    home_network_damage:u64,home_queue_rejected:u64,
    home_grace_ms:u64,home_grace_changes:u64,home_extended_packets:u64,
    integrity_fast_nacks:u64,integrity_fast_packets:u64,integrity_texture_resyncs:u64,
    track_id: Option<MediaStreamTrackId>,
    receiver_id: Option<RTCRtpReceiverId>,
    ssrc: Option<u32>,
    rtp: rtp::VideoRtp,
    pub(crate) decoder: VideoDecodeWorker,
    pub(crate) latest_frame: Option<(u64, DecodedFrame)>,
    next_frame_id: u64,
    pub(crate) received_packet: bool,
    last_stats_report: Instant,
    session_started_at:Instant,
    stats: VideoStats,
    bitrate: AdaptiveBitrate,
    last_decoder_error_logged: Option<Instant>,
    pending_recovery_log: bool,
    expected_video_sequence: Option<u16>,
    missing_video_packets: Vec<(u16, Instant, bool)>,
    late_age_us:u64,unrequested_samples:u64,expired_missing:u64,untracked_missing:u64,unrequested_late:u64,
    last_nack_report: Option<Instant>,
    last_rtp_arrival: Option<(Instant, u32)>,
    max_rtp_gap_us:u64,
    jitter_us: u64,
    rtt_us:Option<u64>,
    repair_rtt_us:Option<u64>,
    profile: StreamProfile,
    last_status_damage: (u64, u64),
    cadence:crate::streaming::hud::SourceCadence,
}

impl VideoReceiver {
    pub(crate) fn decoded_frame_id(&self)->u64{self.next_frame_id}
    pub(crate) fn waiting_for_keyframe(&self)->bool{self.rtp.waiting_for_keyframe()}
    pub(super) fn loss_state(&self)->(u64,u64){(self.rtp.losses,self.jitter_us)}
    pub(crate) fn recent_rtp(&self,now:Instant)->bool{self.last_rtp_arrival.is_some_and(|(at,_)|now.saturating_duration_since(at)<Duration::from_millis(250))}
    pub(crate) fn new(
        config: DecoderConfig,
        direct_output: Arc<DirectVideoOutput>,
        home:bool,
    ) -> Result<Self> {
        if home{crate::diagnostics::step("home_policy","B422_ACTIVE");}else{crate::diagnostics::step("b394_integrity","CLOUD_ONLY_NO_NEW_BUFFER");}
        Ok(Self {
            home,home_last_pressure:None,home_network_damage:0,home_queue_rejected:0,home_grace_ms:0,home_grace_changes:0,home_extended_packets:0,
            integrity_fast_nacks:0,integrity_fast_packets:0,integrity_texture_resyncs:0,
            track_id: None,
            receiver_id: None,
            ssrc: None,
            rtp: rtp::VideoRtp::new(),
            decoder: VideoDecodeWorker::spawn(config, direct_output,home)?,
            latest_frame: None,
            next_frame_id: 0,
            received_packet: false,
            last_stats_report: Instant::now(),
            session_started_at:Instant::now(),
            stats: VideoStats::default(),
            bitrate: AdaptiveBitrate::for_session(home),
            last_decoder_error_logged: None,
            pending_recovery_log: false,
            expected_video_sequence: None,
            missing_video_packets: Vec::with_capacity(NACK_MAX_PENDING),
            late_age_us:0,unrequested_samples:0,expired_missing:0,untracked_missing:0,unrequested_late:0,
            last_nack_report: None,
            last_rtp_arrival: None,
            max_rtp_gap_us:0,
            jitter_us: 0,
            rtt_us:None,
            repair_rtt_us:None,
            profile: active_stream_profile(),
            last_status_damage: (0, 0),
            cadence:Default::default(),
        })
    }

    pub(crate) fn open(
        &mut self,
        track_id: MediaStreamTrackId,
        receiver_id: RTCRtpReceiverId,
        ssrc: u32,
    ) {
        self.track_id = Some(track_id);
        self.receiver_id = Some(receiver_id);
        self.ssrc = Some(ssrc);
        self.expected_video_sequence = None;
        self.missing_video_packets.clear();
        self.late_age_us=0;self.unrequested_samples=0;self.expired_missing=0;self.untracked_missing=0;self.unrequested_late=0;
        self.last_nack_report = None;
        self.last_rtp_arrival = None;
        self.max_rtp_gap_us=0;
        self.jitter_us = 0;self.rtt_us=None;self.repair_rtt_us=None;
        self.home_last_pressure=None;self.home_grace_ms=0;self.home_grace_changes=0;self.home_extended_packets=0;
        self.cadence=Default::default();
    }

    pub(crate) fn handles(&self, track_id: &MediaStreamTrackId) -> bool {
        self.track_id.as_ref() == Some(track_id)
    }

    pub(crate) fn receive(&mut self, packet: Packet, keyframe_requested: &mut bool) {
        self.received_packet = true;
        // Measure actual received payload, not requested encoder bitrate.
        self.stats.rx_payload_bytes = self.stats.rx_payload_bytes
            .saturating_add(packet.payload.len() as u64);
        let now = Instant::now();
        self.observe_rtp_jitter(now, packet.header.timestamp);
        self.record_video_sequence(packet.header.sequence_number, now);
        let jitter_ms = self.jitter_us / 1_000;
        // Keep RTP packets in decoding order. Quality favors resilience;
        // low-latency narrows but never disables the H264 recovery window.
        let grace_ms = match self.profile {
            StreamProfile::LowLatency => (16 + jitter_ms / 2).clamp(16, 24),
            StreamProfile::Balanced => (24 + jitter_ms).clamp(24, 40),
            StreamProfile::Quality => (32 + jitter_ms).clamp(32, 48),
        };
        let grace_ms=crate::streaming::policy::adaptive_reorder_grace_ms(grace_ms,crate::settings::latency_mode(),self.profile==StreamProfile::LowLatency,self.jitter_us,self.rtp.waiting_for_keyframe()||!self.missing_video_packets.is_empty());
        let grace_ms=if self.home{
            let missing=!self.missing_video_packets.is_empty();
            if missing||self.jitter_us>=5_000{self.home_last_pressure=Some(now);}
            let recent=self.home_last_pressure.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(1));
            let chosen=crate::streaming::policy::home_b422_reorder_ms(grace_ms,self.jitter_us,self.rtt_us,missing,recent);
            if chosen!=self.home_grace_ms{self.home_grace_changes=self.home_grace_changes.saturating_add(1);self.home_grace_ms=chosen;}
            if chosen>grace_ms{self.home_extended_packets=self.home_extended_packets.saturating_add(1);}
            chosen
        }else{crate::streaming::policy::cloud_b456_reorder_ms(grace_ms,self.jitter_us,self.rtt_us,!self.missing_video_packets.is_empty(),self.rtp.waiting_for_keyframe())};
        self.rtp.set_reorder_grace_ms(grace_ms);
        if !self.home {
            self.rtp.repair_before(&packet,&self.missing_video_packets,self.repair_rtt_us,self.jitter_us);
        }
        self.bitrate.packet_received();
        let sample_stats = self.rtp.receive(&self.decoder, packet, keyframe_requested);
        self.stats.dropped = self
            .stats
            .dropped
            .saturating_add(sample_stats.dropped as u64);
        if self.home{
            self.home_network_damage=self.home_network_damage.saturating_add(sample_stats.network_damaged as u64);
            self.home_queue_rejected=self.home_queue_rejected.saturating_add(sample_stats.queue_rejected as u64);
            self.bitrate.frame_damaged(sample_stats.network_damaged as u64);
        }else{self.bitrate.frame_damaged(sample_stats.network_damaged as u64);}
        if let Some(duration)=sample_stats.source_frame_duration_us {
            self.stats.last_sample_duration_us=Some(duration);self.cadence.observe(duration);
        }
        if sample_stats.encoded_resolution.is_some() {
            self.stats.encoded_resolution = sample_stats.encoded_resolution;
        }
    }

    pub(crate) fn expire_video_hold(&mut self,keyframe_requested:&mut bool){
        let s=self.rtp.expire_held(&self.decoder,keyframe_requested);
        self.stats.dropped=self.stats.dropped.saturating_add(s.dropped as u64);
        if self.home{self.home_network_damage=self.home_network_damage.saturating_add(s.network_damaged as u64);self.home_queue_rejected=self.home_queue_rejected.saturating_add(s.queue_rejected as u64);self.bitrate.frame_damaged(s.network_damaged as u64);}else{self.bitrate.frame_damaged(s.network_damaged as u64);}
        if let Some(d)=s.source_frame_duration_us{self.stats.last_sample_duration_us=Some(d);self.cadence.observe(d);}
        if s.encoded_resolution.is_some(){self.stats.encoded_resolution=s.encoded_resolution;}
    }
    pub(crate) fn drain_decoder(&mut self, keyframe_requested: &mut bool) {
        let mut decode_errors = 0u64;
        if self.decoder.reference_loss_pending(){
            self.decoder.begin_resync();self.rtp.wait_for_keyframe();*keyframe_requested=true;
            self.integrity_texture_resyncs=self.integrity_texture_resyncs.saturating_add(1);
            self.stats.dropped=self.stats.dropped.saturating_add(1);
            crate::diagnostics::step("b394_reference_loss","TEXTURE_GAP_WAIT_CLEAN_IDR");
        }
        while let Some(result) = self
            .decoder
            .latest_result
            .lock()
            .ok()
            .and_then(|mut latest| latest.take())
        {
            match result {
                Ok(frame) => {
                    if self.pending_recovery_log {
                        crate::diagnostics::step("h264_decoder", "RECOVERED_AFTER_ERROR");
                        self.pending_recovery_log = false;
                    }
                    self.next_frame_id = self.next_frame_id.wrapping_add(1);
                    self.latest_frame = Some((self.next_frame_id, frame));
                }
                Err(error) => {
                    eprintln!("Failed to decode H264 video frame: {error}");
                    decode_errors = decode_errors.saturating_add(1);
                    *keyframe_requested = true;
                }
            }
        }

        if decode_errors > 0 {
            let now = Instant::now();
            if self.last_decoder_error_logged.is_none_or(|old| {
                now.duration_since(old) >= Duration::from_secs(3)
            }) {
                crate::diagnostics::step("h264_decoder", "RESET_AND_KEYFRAME_REQUESTED");
                self.last_decoder_error_logged = Some(now);
            }
            self.pending_recovery_log = true;
            // Local decoder errors do not establish network congestion.
            self.stats.decode_errors = self.stats.decode_errors.saturating_add(decode_errors);
            self.decoder.reset_decoder();
            self.rtp.wait_for_keyframe();
        }
    }

    pub(crate) fn take_rtp_gap_us(&mut self,now:Instant)->u64 {
        let silence=self.last_rtp_arrival.map_or(0,|(at,_)|now.saturating_duration_since(at).as_micros() as u64);
        std::mem::take(&mut self.max_rtp_gap_us).max(silence)
    }

    pub(super) fn take_video_work(&mut self) -> crate::diagnostics::VideoWork {
        std::mem::take(&mut self.rtp.work)
    }

    /// RFC3550-style interarrival jitter approximation in microseconds.
    /// RTP video uses a 90 kHz clock; no server timestamps or identities are stored.
    fn observe_rtp_jitter(&mut self, now: Instant, timestamp: u32) {
        if let Some((last_at, last_timestamp)) = self.last_rtp_arrival {
            let elapsed_us = now.saturating_duration_since(last_at).as_micros() as i64;
            self.max_rtp_gap_us=self.max_rtp_gap_us.max(elapsed_us as u64);
            let media_us = (timestamp.wrapping_sub(last_timestamp) as i32 as i64)
                .saturating_mul(1_000_000) / 90_000;
            let delta = elapsed_us.saturating_sub(media_us).unsigned_abs().min(250_000);
            self.jitter_us = (self.jitter_us.saturating_mul(15) + delta) / 16;
        }
        self.last_rtp_arrival = Some((now, timestamp));
    }

    /// Observe sequence gaps without assuming late packets are irretrievably lost.
    /// A missing packet is discarded from this list on arrival or after 180ms.
    fn record_video_sequence(&mut self, sequence: u16, now: Instant) {
        self.expire_missing(now);
        if let Some(index)=self.missing_video_packets.iter().position(|(seq,_,_)|*seq==sequence){
            let (_,at,requested)=self.missing_video_packets.remove(index);
            self.stats.recovered_or_late_packets=self.stats.recovered_or_late_packets.saturating_add(1);
            if !requested{
                let us=now.saturating_duration_since(at).as_micros().min(180_000) as u64;
                self.late_age_us=if self.unrequested_samples==0{us}else{(self.late_age_us.saturating_mul(7)+us)/8};
                self.unrequested_samples=self.unrequested_samples.saturating_add(1);
                self.unrequested_late=self.unrequested_late.saturating_add(1);
            }
        }
        if let Some(expected) = self.expected_video_sequence {
            let distance = sequence.wrapping_sub(expected);
            if distance == 0 {
                self.expected_video_sequence = Some(sequence.wrapping_add(1));
            } else if distance < 32768 {
                if distance <= NACK_MAX_GAP {
                    self.stats.detected_sequence_gaps = self.stats.detected_sequence_gaps.saturating_add(u64::from(distance));
                    for offset in 0..distance {
                        if self.missing_video_packets.len() >= NACK_MAX_PENDING {
                            self.untracked_missing=self.untracked_missing.saturating_add(u64::from(distance-offset));break;
                        }
                        let lost = expected.wrapping_add(offset);
                        if !self.missing_video_packets.iter().any(|(seq,_,_)| *seq == lost) {
                            self.missing_video_packets.push((lost,now,false));
                        }
                    }
                }else{self.untracked_missing=self.untracked_missing.saturating_add(u64::from(distance));}
                self.expected_video_sequence = Some(sequence.wrapping_add(1));
            }
            // Very old/out-of-order packet: do not advance the sequence cursor.
        } else {
            self.expected_video_sequence = Some(sequence.wrapping_add(1));
        }
    }

    /// Real, bounded receiver-side RTCP NACK. The remote sender may ignore it,
    /// but this at least asks for missing packets rather than merely advertising
    /// NACK in the SDP. The peer type remains unchanged (Vita RTC compatibility).
    fn expire_missing(&mut self,now:Instant){
        // Insertions are chronological; remove()/retain() preserve order.
        // Avoid scanning the entire tracker on every RTP packet or pump.
        if self.missing_video_packets.first().is_none_or(|(_,at,_)|now.saturating_duration_since(*at)<=NACK_EXPIRY){return;}
        let before=self.missing_video_packets.len();self.missing_video_packets.retain(|(_,at,_)|now.saturating_duration_since(*at)<=NACK_EXPIRY);self.expired_missing=self.expired_missing.saturating_add((before-self.missing_video_packets.len()) as u64);}
    pub(super) fn set_rtt(&mut self,reading:Option<crate::streaming::hud::RttReading>,now:Instant){
        let age=reading.map(|r|now.saturating_duration_since(r.observed_at));
        self.rtt_us=reading.filter(|_|age.is_some_and(|a|a<Duration::from_secs(10))).map(|r|r.current_us);
        self.repair_rtt_us=reading.filter(|_|age.is_some_and(|a|a<Duration::from_secs(4))).map(|r|r.current_us);
    }
    fn nack_grace_ms(&self)->u64{let base=if self.profile==StreamProfile::LowLatency || self.rtp.waiting_for_keyframe(){12}else{crate::streaming::policy::nack_grace_ms(crate::settings::latency_mode(),self.late_age_us,self.unrequested_samples)};crate::streaming::policy::rtt_nack_grace_ms(base,self.jitter_us,self.rtt_us,self.rtp.waiting_for_keyframe())}
    pub(crate) fn request_nack(&mut self, peer: &mut RTCPeerConnection, now: Instant) {
        self.expire_missing(now);
        if self.missing_video_packets.is_empty(){return;}
        let since=self.last_nack_report.map(|last|now.saturating_duration_since(last));
        let normal_due=since.is_none_or(|d|d>=NACK_INTERVAL);
        // Only use the earlier slot for a new, recent unrequested gap on a
        // measured usable path. Retries retain the old 35ms cadence.
        let since_us=since.map(|d|d.as_micros() as u64);
        let fast_allowed=if self.home{
            crate::streaming::policy::home_b463_fast_nack(since_us,self.rtt_us,self.jitter_us)
        }else{crate::streaming::policy::integrity_fast_nack(since_us,self.rtt_us,self.jitter_us)};
        if !normal_due&&!fast_allowed{return;}
        let grace=Duration::from_millis(self.nack_grace_ms());
        let mut selected=[0u16;NACK_REPORT_LIMIT];let mut count=0;
        let mut expedited=false;
        if fast_allowed{
            for (seq,at,requested) in &self.missing_video_packets{
                let age=now.saturating_duration_since(*at).as_micros() as u64;
                if !*requested&&crate::streaming::policy::integrity_fresh_gap(age)&&count<NACK_REPORT_LIMIT{selected[count]=*seq;count+=1;}
            }
            expedited=count>0;
        }
        if normal_due{
            // Fresh gaps before retransmission retries. Keep the existing
            // report cadence and maximum size to bound control traffic.
            for retry in [false,true]{
                for (seq,at,requested) in &self.missing_video_packets{
                    if *requested==retry&&now.saturating_duration_since(*at)>=grace&&count<NACK_REPORT_LIMIT&&!selected[..count].contains(seq){selected[count]=*seq;count+=1;}
                }
            }
        }
        let nacks:Vec<_>=selected[..count].iter().map(|seq|rtcp::transport_feedbacks::transport_layer_nack::NackPair::new(*seq)).collect();
        if nacks.is_empty() {
            return;
        }
        if let (Some(receiver_id), Some(ssrc)) = (self.receiver_id, self.ssrc)
            && let Some(mut receiver) = peer.rtp_receiver(receiver_id)
        {
            let report_count = nacks.len() as u64;
            let nack = rtcp::transport_feedbacks::transport_layer_nack::TransportLayerNack {
                sender_ssrc: 0,
                media_ssrc: ssrc,
                nacks,
            };
            if receiver.write_rtcp(vec![Box::new(nack)]).is_ok() {
                for (seq,_,requested) in &mut self.missing_video_packets{if selected[..count].contains(seq){*requested=true;}}
                self.last_nack_report = Some(now);
                if expedited{self.integrity_fast_nacks=self.integrity_fast_nacks.saturating_add(1);self.integrity_fast_packets=self.integrity_fast_packets.saturating_add(report_count);}
                self.stats.nack_requests = self.stats.nack_requests.saturating_add(1);
                self.stats.nack_packets = self.stats.nack_packets.saturating_add(report_count);
            }
        }
    }

    /// RTCP REMB is a bounded receiver request; the service may ignore it.
    /// Never send 1080p/1440p metadata or renegotiate a larger decoder surface.
    pub(crate) fn adapt_bitrate(&mut self, peer: &mut RTCPeerConnection, now: Instant,reading:Option<crate::streaming::hud::RttReading>) {
        if self.home{self.bitrate.observe_home_pressure(now,self.decoder.pending_count()>=4,self.jitter_us,self.rtt_us);}
        else{self.bitrate.observe_cloud_pressure(now,self.decoder.pending_count()>=4,reading.map(|r|(r.observed_at,r.current_us)),self.jitter_us,self.rtp.waiting_for_keyframe());}
        let Some(bitrate) = self.bitrate.sample(now) else { return; };
        if let (Some(receiver_id), Some(ssrc)) = (self.receiver_id, self.ssrc)
            && let Some(mut receiver) = peer.rtp_receiver(receiver_id) {
            let feedback = rtcp::payload_feedbacks::receiver_estimated_maximum_bitrate::
                ReceiverEstimatedMaximumBitrate {
                    sender_ssrc: 0,
                    bitrate: bitrate as f32,
                    ssrcs: vec![ssrc],
                };
            if let Err(error) = receiver.write_rtcp(vec![Box::new(feedback)]) {
                eprintln!("720p bitrate feedback could not be sent: {error}");
            }
        }
    }

    pub(crate) fn keyframe_decoder_ready(&self)->bool{self.decoder.recovery_accepts(true)}
    pub(crate) fn request_keyframe(&self, peer: &mut RTCPeerConnection) {
        // A PLI needs both identifiers recorded when the remote video track was opened.
        if let (Some(receiver_id), Some(ssrc)) = (self.receiver_id, self.ssrc)
            && let Some(mut receiver) = peer.rtp_receiver(receiver_id)
        {
            let pli = rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication {
                sender_ssrc: 0,
                media_ssrc: ssrc,
            };
            let _ = receiver.write_rtcp(vec![Box::new(pli)]);
        }
    }

    pub(crate) fn status(&mut self, now: Instant) -> Option<(String,crate::streaming::hud::StreamHud)> {
        if now.duration_since(self.last_stats_report) < STREAM_STATS_INTERVAL {
            return None;
        }
        let elapsed = now.duration_since(self.last_stats_report).as_secs_f64();
        self.last_stats_report = now;
        if self.home{crate::diagnostics::home_damage_window(self.home_network_damage,self.home_queue_rejected);crate::diagnostics::home_reorder_window(self.home_grace_ms,self.home_grace_changes,self.home_extended_packets,self.missing_video_packets.len(),self.jitter_us,self.rtt_us);self.home_grace_changes=0;self.home_extended_packets=0;}
        if !self.home{crate::diagnostics::integrity_window(self.integrity_fast_nacks,self.integrity_fast_packets,self.integrity_texture_resyncs);self.integrity_fast_nacks=0;self.integrity_fast_packets=0;self.integrity_texture_resyncs=0;}
        let rx_mbps = (self.stats.rx_payload_bytes as f64) * 8.0
            / elapsed / 1_000_000.0;
        self.stats.rx_payload_bytes = 0;
        let healthy=self.stats.dropped==self.last_status_damage.0 && self.stats.decode_errors==self.last_status_damage.1 && self.missing_video_packets.is_empty() && !self.rtp.waiting_for_keyframe() && (0.5..=2.0).contains(&elapsed);
        self.bitrate.observe_link((rx_mbps*1_000_000.0) as u32,healthy);
        self.last_status_damage = (self.stats.dropped, self.stats.decode_errors);

        // Observation only; keep the v0.3.1 receive/decode decisions unchanged.
        crate::diagnostics::metrics((rx_mbps * 1000.0) as u64, self.jitter_us, self.stats.detected_sequence_gaps, self.stats.recovered_or_late_packets, self.stats.dropped, self.stats.decode_errors, (self.bitrate.current_mbps() * 1000.0) as u64, self.rtp.waiting_for_keyframe());
        let playback = crate::streaming::video::metrics::snapshot();
        let performance = crate::streaming::video::metrics::summary(&playback);
        let source_fps = self
            .stats
            .last_sample_duration_us
            .filter(|duration| *duration > 0)
            .map(|duration| 1_000_000 / duration)
            .unwrap_or(0);
        let encoded_resolution = self
            .stats
            .encoded_resolution
            .map(|(width, height)| format!("{width}x{height}"))
            .unwrap_or_else(|| "?".to_owned());
        let hud=crate::streaming::hud::StreamHud {at:now,elapsed,session_secs:now.saturating_duration_since(self.session_started_at).as_secs(),server:None,encoded:self.stats.encoded_resolution,source_fps:self.cadence.estimate(),playback,rtt:None,rx_bps:0,tx_bps:0,rx_total:0,tx_total:0,rx_packets:0,tx_packets:0,socket_errors:0,video_bps:(rx_mbps*1_000_000.0) as u64,requested_bps:(self.bitrate.current_mbps()*1_000_000.0) as u64,jitter_us:self.jitter_us,gaps:self.stats.detected_sequence_gaps,late:self.stats.recovered_or_late_packets,nacks:self.stats.nack_requests,nack_packets:self.stats.nack_packets,unrequested_late:self.unrequested_late,expired_missing:self.expired_missing,untracked_missing:self.untracked_missing,nack_grace_ms:self.nack_grace_ms(),waiting:self.rtp.waiting_for_keyframe(),dropped:self.stats.dropped,errors:self.stats.decode_errors};
        Some((format!(
            "enc:{encoded_resolution} srcfps:{source_fps} {performance} rx:{rx_mbps:.1}Mbps remb:{:.1}Mbps jitter:{}ms gaps:{} late:{} nack:{}/{} wait:{} drop:{} err:{}",
            self.bitrate.current_mbps(),
            self.jitter_us / 1_000,
            self.stats.detected_sequence_gaps,
            self.stats.recovered_or_late_packets,
            self.stats.nack_requests,
            self.stats.nack_packets,
            u8::from(self.rtp.waiting_for_keyframe()),
            self.stats.dropped,
            self.stats.decode_errors,
        ),hud))
    }
}

pub(crate) struct AudioReceiver {
    track_id: Option<MediaStreamTrackId>,
    rtp: rtp::AudioRtp,
    pub(crate) packets: Vec<crate::streaming::audio::AudioPacket>,
}

impl AudioReceiver {
    pub(crate) fn new(sample_rate: u32, payload_type: u8) -> Self {
        Self {
            track_id: None,
            rtp: rtp::AudioRtp::new(sample_rate, payload_type),
            packets: Vec::new(),
        }
    }

    pub(crate) fn open(&mut self, track_id: MediaStreamTrackId) {
        self.track_id = Some(track_id);
    }

    pub(crate) fn handles(&self, track_id: &MediaStreamTrackId) -> bool {
        self.track_id.as_ref() == Some(track_id)
    }

    pub(crate) fn receive(&mut self, packet: Packet) {
        self.rtp.receive(packet, &mut self.packets);
    }
}
