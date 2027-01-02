use crate::api::streaming::rtc::media::{AudioReceiver, VideoReceiver};
use crate::api::streaming::rtc::transport::RtcTransport;
use crate::streaming::input::{GamepadFrame, PointerEvent};
use crate::streaming::video::{DecoderConfig, DirectVideoOutput};
use anyhow::{Context, Result};
use rtc::peer_connection::RTCPeerConnection;
use rtc::peer_connection::event::{RTCDataChannelEvent, RTCPeerConnectionEvent, RTCTrackEvent};
use rtc::peer_connection::message::RTCMessage;
use rtc::peer_connection::sdp::RTCSessionDescription;
use rtc::peer_connection::state::RTCPeerConnectionState;
use rtc::peer_connection::transport::RTCIceCandidateInit;
use rtc::rtp_transceiver::rtp_sender::RtpCodecKind;
use rtc::sansio::Protocol;
use std::sync::Arc;
use std::time::{Duration, Instant};

const KEYFRAME_REQUEST_COOLDOWN: Duration = Duration::from_millis(500);
const INITIAL_VIDEO_GRACE: Duration = Duration::from_millis(500);
const INITIAL_VIDEO_KEYFRAME_INTERVAL: Duration = Duration::from_millis(500);

pub(crate) struct RtcSessionConfig {
    pub home: bool,
    pub stun_server: &'static str,
    pub route_probe: &'static str,
    pub audio_sample_rate: u32,
    pub audio_payload_type: u8,
    pub decoder: DecoderConfig,
}

/// Provider-specific hooks invoked by the reusable RTC session.
pub(crate) trait RtcSessionBackend {
    fn handle_channel_open(
        &mut self,
        peer: &mut RTCPeerConnection,
        channel_id: rtc::data_channel::RTCDataChannelId,
    );
    fn handle_channel_message(
        &mut self,
        peer: &mut RTCPeerConnection,
        channel_id: rtc::data_channel::RTCDataChannelId,
        data: &[u8],
    );
    fn send_gamepad_frame(&mut self, peer: &mut RTCPeerConnection, frame: GamepadFrame) -> bool;
    fn send_pointer_event(&mut self, peer: &mut RTCPeerConnection, event: PointerEvent);
    fn notify_keyframe_requested(&mut self, peer: &mut RTCPeerConnection);
    fn server_video_size(&self) -> Option<(u32, u32)>;
}

pub(crate) struct RtcSession<B: RtcSessionBackend> {
    pub(crate) peer: RTCPeerConnection,
    pub(crate) transport: RtcTransport,
    pub(crate) backend: B,
    pub connection_state: RTCPeerConnectionState,
    pub(crate) video: VideoReceiver,
    pub(crate) audio: AudioReceiver,
    home:bool,
    last_keyframe_request: Option<Instant>,
    last_pli_loss: u64,
    last_fast_pli: Option<Instant>,
    deferred_keyframe: bool,
    last_pump:Option<Instant>,
    last_cycle: crate::diagnostics::RtcCycle,
    rtc_window: crate::diagnostics::RtcWindow,
    last_decoded_at:Option<Instant>,
    last_decoded_id:u64,
    stall_pli_sent:bool,
    initial_video_watchdog_started_at: Option<Instant>,
    last_initial_video_keyframe_request: Option<Instant>,
    pub status: String,
    pub(crate) hud:Option<crate::streaming::hud::StreamHud>,
    last_network_counters:(u64,u64),
    rtt_pair:String,rtt:Option<crate::streaming::hud::RttReading>,last_rtt_poll:Option<Instant>,
}

impl<B: RtcSessionBackend> RtcSession<B> {
    pub async fn new(
        mut peer: RTCPeerConnection,
        backend: B,
        config: RtcSessionConfig,
        direct_output: Arc<DirectVideoOutput>,
    ) -> Result<Self> {
        let transport =
            RtcTransport::bind(&mut peer, config.stun_server, config.route_probe).await?;
        let video = VideoReceiver::new(config.decoder, direct_output,config.home)?;

        Ok(Self {
            peer,
            transport,
            backend,
            connection_state: RTCPeerConnectionState::New,
            video,
            audio: AudioReceiver::new(config.audio_sample_rate, config.audio_payload_type),
            home:config.home,
            last_keyframe_request: None,
            last_pli_loss:0, last_fast_pli:None,
            deferred_keyframe:false,last_pump:None,
            last_cycle:Default::default(),rtc_window:Default::default(),
            last_decoded_at:None,last_decoded_id:0,stall_pli_sent:false,
            initial_video_watchdog_started_at: None,
            last_initial_video_keyframe_request: None,
            status: "Negotiating WebRTC connection".to_owned(),
            hud:None,last_network_counters:(0,0),rtt_pair:String::new(),rtt:None,last_rtt_poll:None,
        })
    }

    pub fn create_offer(&mut self) -> Result<RTCSessionDescription> {
        let offer = self
            .peer
            .create_offer(None)
            .context("failed to create rtc offer")?;
        self.peer
            .set_local_description(offer.clone())
            .context("failed to set local rtc description")?;
        Ok(offer)
    }

    pub fn set_remote_answer(&mut self, sdp: impl Into<String>) -> Result<()> {
        let answer = RTCSessionDescription::answer(sdp.into());
        self.peer
            .set_remote_description(answer?)
            .context("failed to set remote rtc answer")
    }

    pub fn close(&mut self) -> Result<()> {
        self.peer
            .close()
            .context("failed to close rtc peer connection")
    }

    pub fn add_remote_candidate(&mut self, candidate: RTCIceCandidateInit) -> Result<()> {
        self.peer
            .add_remote_candidate(candidate)
            .context("failed to add remote ICE candidate")
    }

    pub async fn pump(&mut self) -> Result<Vec<RTCIceCandidateInit>> {
        let start=Instant::now();
        if let Some(last)=self.last_pump.replace(start) {
            self.rtc_window.observe(start.saturating_duration_since(last).as_micros() as u64,
                std::mem::take(&mut self.last_cycle));
        }
        self.transport.flush(&mut self.peer).await;
        let receive_start = Instant::now();
        let (datagrams, budget_hit) = self.transport.receive(&mut self.peer, receive_start);
        let media_start = Instant::now();
        self.video.set_rtt(self.rtt,media_start);
        let gathered_candidates = self.handle_peer_events();
        let mut keyframe_requested = self.handle_peer_messages();
        self.video.expire_video_hold(&mut keyframe_requested);
        self.video.drain_decoder(&mut keyframe_requested);

        let now = Instant::now();
        // rtc-rs is sans-I/O, so its expired internal timer must be advanced by our pump.
        if let Some(deadline) = self.peer.poll_timeout()
            && now >= deadline
        {
            let _ = self.peer.handle_timeout(now);
        }
        if self.initial_video_keyframe_due(now) {
            eprintln!("No initial video RTP after WebRTC connected; requesting a keyframe");
            keyframe_requested = true;
        }
        // Only after actual video has been decoded. A silent lobby or SDP setup
        // must not be mistaken for a frozen live session.
        let decoded=self.video.decoded_frame_id();
        if self.connection_state!=RTCPeerConnectionState::Connected{self.last_decoded_at=None;self.stall_pli_sent=false;}
        else if decoded!=self.last_decoded_id || (decoded>0 && self.last_decoded_at.is_none()){
            self.last_decoded_id=decoded;self.last_decoded_at=Some(now);self.stall_pli_sent=false;
        }else if let Some(at)=self.last_decoded_at{
            let elapsed=now.saturating_duration_since(at);
            if elapsed>=Duration::from_secs(if self.home{8}else{20}){crate::diagnostics::step("video_watchdog",if self.home{"STALL_8S"}else{"STALL_20S"});self.close()?;self.connection_state=RTCPeerConnectionState::Closed;}
            else if elapsed>=Duration::from_secs(4) && !self.stall_pli_sent{keyframe_requested=true;self.stall_pli_sent=true;crate::diagnostics::step("video_watchdog","PLI_4S");}
        }
        // Home only: retry on confirmed post-startup stalls while awaiting IDR and
        // RTP still arrives. Avoid extra PLI bursts during healthy decoding.
        if self.home&&self.connection_state==RTCPeerConnectionState::Connected&&self.video.received_packet{
            let stalled=self.last_decoded_at.is_some_and(|at|now.saturating_duration_since(at)>=Duration::from_millis(750));
            keyframe_requested|=crate::streaming::policy::home_keyframe_due(self.video.waiting_for_keyframe(),stalled,self.video.recent_rtp(now));
        }
        // Cloud: retry only during a real post-startup stall with ongoing RTP
        // and a broken reference chain. Repeated retries stay at 500 ms.
        if !self.home&&self.connection_state==RTCPeerConnectionState::Connected&&self.video.received_packet{
            let stalled=self.last_decoded_at.is_none_or(|at|now.saturating_duration_since(at)>=Duration::from_millis(250));
            keyframe_requested|=crate::streaming::policy::home_keyframe_due(self.video.waiting_for_keyframe(),stalled,self.video.recent_rtp(now));
        }
        self.request_keyframe(keyframe_requested, now);
        if self.connection_state == RTCPeerConnectionState::Connected {
            self.video.request_nack(&mut self.peer, now);
            self.video.adapt_bitrate(&mut self.peer, now,self.rtt);
        }
        if let Some((status,mut hud)) = self.video.status(now) {
            let (rx,tx,rp,tp,errors)=self.transport.counters();
            hud.rx_bps=crate::streaming::hud::rate(rx.saturating_sub(self.last_network_counters.0),hud.elapsed);
            hud.tx_bps=crate::streaming::hud::rate(tx.saturating_sub(self.last_network_counters.1),hud.elapsed);
            self.last_network_counters=(rx,tx);
            hud.rx_total=rx;hud.tx_total=tx;hud.rx_packets=rp;hud.tx_packets=tp;hud.socket_errors=errors;
            hud.server=self.backend.server_video_size();
            self.sample_rtt(now);hud.rtt=self.rtt;
            crate::diagnostics::flow_window(&hud,std::mem::take(&mut self.rtc_window),
                self.video.take_rtp_gap_us(now),self.transport.take_udp_gap_us(now));
            crate::diagnostics::hud_metrics(&hud);
            self.hud=Some(hud);
            self.status = if let Some((width, height)) = self.backend.server_video_size() {
                format!("srv:{width}x{height} {status}")
            } else {
                format!("srv:? {status}")
            };
            eprintln!("{}", self.status);
        }

        let flush_start = Instant::now();
        self.transport.flush(&mut self.peer).await;
        let end = Instant::now();
        self.last_cycle = crate::diagnostics::RtcCycle {
            total_us: end.duration_since(start).as_micros() as u64,
            send_us: (receive_start.duration_since(start) + end.duration_since(flush_start)).as_micros() as u64,
            receive_us: media_start.duration_since(receive_start).as_micros() as u64,
            media_us: now.duration_since(media_start).as_micros() as u64,
            datagrams, budget_hit, video: self.video.take_video_work(),
        };
        Ok(gathered_candidates)
    }

    fn sample_rtt(&mut self,now:Instant){
        use rtc::statistics::{StatsSelector,report::RTCStatsReportEntry};
        if self.connection_state!=RTCPeerConnectionState::Connected{self.rtt=None;self.rtt_pair.clear();return;}
        if self.last_rtt_poll.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(2)){return;}
        self.last_rtt_poll=Some(now);
        let report=self.peer.get_stats(now,StatsSelector::None);
        let selected=report.transport().map(|t|t.selected_candidate_pair_id.as_str()).unwrap_or("");
        let pair=if selected.is_empty(){
            let mut nominated=report.candidate_pairs().filter(|p|p.nominated);
            let first=nominated.next();if nominated.next().is_none(){first}else{None}
        }else{match report.get(selected){Some(RTCStatsReportEntry::IceCandidatePair(p))=>Some(p),_=>None}};
        let Some(pair)=pair else{self.rtt=None;self.rtt_pair.clear();return;};
        if self.rtt_pair!=pair.stats.id{self.rtt_pair=pair.stats.id.clone();self.rtt=None;}
        if let Some((current_us,average_us))=crate::streaming::hud::rtt_values(pair.current_round_trip_time,pair.total_round_trip_time,pair.responses_received){
            if self.rtt.is_none_or(|r|r.responses!=pair.responses_received){
                self.rtt=Some(crate::streaming::hud::RttReading{current_us,average_us,responses:pair.responses_received,observed_at:now});
            }
        }else{self.rtt=None;}
    }
    fn initial_video_keyframe_due(&mut self, now: Instant) -> bool {
        if self.video.received_packet {
            self.initial_video_watchdog_started_at = None;
            self.last_initial_video_keyframe_request = None;
            return false;
        }
        if self.connection_state != RTCPeerConnectionState::Connected {
            self.initial_video_watchdog_started_at = None;
            self.last_initial_video_keyframe_request = None;
            return false;
        }

        let connected_at = *self.initial_video_watchdog_started_at.get_or_insert(now);
        if now.duration_since(connected_at) < INITIAL_VIDEO_GRACE {
            return false;
        }
        if self
            .last_initial_video_keyframe_request
            .is_some_and(|requested_at| {
                now.duration_since(requested_at) < INITIAL_VIDEO_KEYFRAME_INTERVAL
            })
        {
            return false;
        }

        self.last_initial_video_keyframe_request = Some(now);
        true
    }

    fn handle_peer_events(&mut self) -> Vec<RTCIceCandidateInit> {
        let mut gathered_candidates = Vec::new();
        while let Some(event) = self.peer.poll_event() {
            match event {
                RTCPeerConnectionEvent::OnConnectionStateChangeEvent(state) => {
                    self.connection_state = state;
                    self.status = format!("WebRTC connection: {state:?}");
                }
                RTCPeerConnectionEvent::OnIceCandidateEvent(ice_event) => {
                    if let Ok(candidate) = ice_event.candidate.to_json() {
                        gathered_candidates.push(candidate);
                    }
                }
                RTCPeerConnectionEvent::OnIceCandidateErrorEvent(error) => {
                    eprintln!(
                        "ICE candidate error from {} ({}:{}): {} {}",
                        error.url, error.address, error.port, error.error_code, error.error_text
                    );
                }
                RTCPeerConnectionEvent::OnTrack(RTCTrackEvent::OnOpen(init)) => {
                    let track_kind = self
                        .peer
                        .rtp_receiver(init.receiver_id)
                        .map(|receiver| receiver.track().kind());
                    match track_kind {
                        Some(RtpCodecKind::Video) => {
                            self.video.open(init.track_id, init.receiver_id, init.ssrc);
                            self.status = "Receiving video track".to_owned();
                        }
                        Some(RtpCodecKind::Audio) => {
                            self.audio.open(init.track_id);
                            self.status = "Receiving audio track".to_owned();
                        }
                        _ => {}
                    }
                }
                RTCPeerConnectionEvent::OnDataChannel(RTCDataChannelEvent::OnOpen(channel_id)) => {
                    self.backend.handle_channel_open(&mut self.peer, channel_id);
                }
                _ => {}
            }
        }
        gathered_candidates
    }

    fn handle_peer_messages(&mut self) -> bool {
        let mut keyframe_requested = false;
        while let Some(message) = self.peer.poll_read() {
            match message {
                RTCMessage::RtpPacket(track_id, packet) => {
                    if self.video.handles(&track_id) {
                        self.video.receive(packet, &mut keyframe_requested);
                    } else if self.audio.handles(&track_id) {
                        self.audio.receive(packet);
                    }
                }
                RTCMessage::DataChannelMessage(channel_id, data_message) => {
                    self.backend.handle_channel_message(
                        &mut self.peer,
                        channel_id,
                        &data_message.data,
                    );
                }
                _ => {}
            }
        }
        keyframe_requested
    }

    fn request_keyframe(&mut self, requested: bool, now: Instant) {
        if !requested && !self.deferred_keyframe {return;}
        let waiting=self.video.waiting_for_keyframe();
        let (loss,jitter)=self.video.loss_state();
        let cooldown_elapsed = self.last_keyframe_request.is_none_or(|requested_at| {
            now.duration_since(requested_at) >= KEYFRAME_REQUEST_COOLDOWN
        });
        let elapsed_ms=|at:Option<Instant>|at.map_or(u64::MAX,|t|now.saturating_duration_since(t).as_millis() as u64);
        let fast=!self.home && !cooldown_elapsed && waiting && self.video.recent_rtp(now)
            && crate::streaming::policy::accelerated_pli(
                self.last_pli_loss!=0 && loss!=self.last_pli_loss,
                elapsed_ms(self.last_keyframe_request),elapsed_ms(self.last_fast_pli),
                self.rtt.filter(|r|elapsed_ms(Some(r.observed_at))<4000).map(|r|r.current_us),jitter);
        // Carry one request across asynchronous decoder preparation. A clean
        // frame arriving by itself cancels the pending request.
        if !crate::streaming::policy::keyframe_due(&mut self.deferred_keyframe,requested,
            waiting,self.video.keyframe_decoder_ready(),cooldown_elapsed||fast){return;}
        if fast {
            self.last_fast_pli=Some(now);
            crate::diagnostics::step("b478_recovery","EARLY_PLI_NEW_LOSS");
        }
        self.last_pli_loss=if waiting {loss}else{0};
        self.last_keyframe_request = Some(now);
        if self.home{crate::diagnostics::step("home_recovery","KEYFRAME_REQUEST");}else{crate::diagnostics::step("b394_integrity_pli","KEYFRAME_REQUEST");}
        self.backend.notify_keyframe_requested(&mut self.peer);
        self.video.request_keyframe(&mut self.peer);
    }
}
