//! Conservative 720p-only receiver bitrate feedback.
//! Feedback is a request to the server, not evidence that Xbox changed its encoder.
use std::time::{Duration, Instant};
use crate::settings::{StreamProfile, active_stream_profile};

const MIN_BPS: u32 = 2_500_000;
const MAX_BPS: u32 = 15_000_000;
const START_BPS: u32 = 6_000_000;
// A bounded starting hint, not a persistent bitrate ceiling. Only healthy
// sustained observations are written, once at the end of a session.
fn hint_path(profile:StreamProfile)->&'static str{match profile{StreamProfile::LowLatency=>"ux0:data/xcloud-rust/lab-link-low.txt",StreamProfile::Balanced=>"ux0:data/xcloud-rust/lab-link-balanced.txt",StreamProfile::Quality=>"ux0:data/xcloud-rust/lab-link-quality.txt"}}
fn read_hint(profile:StreamProfile)->u32{
    if cfg!(test){return 0;}
    std::fs::read_to_string(hint_path(profile)).ok().and_then(|s|s.trim().parse::<u32>().ok()).unwrap_or(0)
}
const WINDOW: Duration = Duration::from_secs(1);
const FEEDBACK_INTERVAL: Duration = Duration::from_secs(5);
const CLEAN_INCREASE_INTERVAL: Duration = Duration::from_secs(30);
const CLEAN_INCREASE_STEP_BPS: u32 = 1_000_000;

pub(crate) struct AdaptiveBitrate {
    home:bool,
    home_pressure:bool,
    home_pressure_since:Option<Instant>,
    cloud_pressure_since:Option<Instant>,cloud_pressure:bool,cloud_severe:bool,
    pressure_reading:Option<Instant>,
    used_reading:Option<Instant>,
    recovery_windows:u8,
    recovery_ok:bool,
    target_bps: u32,
    profile: StreamProfile,
    window_started: Instant,
    last_increase: Instant,
    last_feedback: Option<Instant>,
    packets: u64,
    damaged_frames: u64,
    healthy_window:[u32;5],healthy_count:usize,peak_healthy:u32,saved_hint:u32,
}

impl AdaptiveBitrate {
    pub(crate) fn new() -> Self {
        Self::with_profile(active_stream_profile())
    }

    pub(crate) fn for_session(home:bool)->Self{
        if !home{return Self::new();}
        Self::with_session_profile(active_stream_profile(),true)
    }
    pub(crate) fn observe_home_pressure(&mut self,now:Instant,backlog:bool,jitter:u64,rtt:Option<u64>){
        if !self.home{return;}
        if crate::streaming::policy::home_b422_pressure(backlog,jitter,rtt){
            let since=*self.home_pressure_since.get_or_insert(now);
            if now.saturating_duration_since(since)>=Duration::from_millis(200){self.home_pressure=true;}
        }else{self.home_pressure_since=None;}
    }
    pub(crate) fn observe_cloud_pressure(&mut self,now:Instant,backlog:bool,reading:Option<(Instant,u64)>,jitter:u64,waiting:bool){
        if self.home{return;}
        let fresh=reading.filter(|(at,_)|now.saturating_duration_since(*at)<Duration::from_secs(4));
        self.recovery_ok=!waiting && !backlog && jitter<4_000 && fresh.is_some_and(|(_,us)|us<60_000);
        // ICE observations update more slowly than the one-second REMB window.
        // Independent jitter, damage and video silence can still reduce every window.
        let unused=fresh.filter(|(at,_)|Some(*at)!=self.used_reading);
        let rtt=unused.map(|(_,us)|us);
        let severity=crate::streaming::policy::cloud_b456_pressure(backlog,rtt,jitter);
        if severity>0{
            let start=*self.cloud_pressure_since.get_or_insert(now);
            if now.saturating_duration_since(start)>=Duration::from_millis(250){
                self.cloud_pressure=true;
                self.cloud_severe|=severity==2;
                if severity>crate::streaming::policy::cloud_b456_pressure(backlog,None,jitter) {
                    self.pressure_reading=unused.map(|(at,_)|at);
                }
            }
        }else{self.cloud_pressure_since=None;}
    }
    fn with_profile(profile: StreamProfile) -> Self {Self::with_session_profile(profile,false)}
    fn with_session_profile(profile:StreamProfile,home:bool)->Self{
        let now = Instant::now();
        let saved_hint=if home{0}else{read_hint(profile)};
        let initial=if home{crate::streaming::policy::home_initial_bps(profile.starting_bitrate(),profile.bitrate_cap())}else{crate::streaming::policy::bounded_link_hint(profile.starting_bitrate(),profile.bitrate_cap(),saved_hint)};
        Self {
            home,home_pressure:false,home_pressure_since:None,cloud_pressure_since:None,cloud_pressure:false,cloud_severe:false,
            pressure_reading:None,used_reading:None,recovery_windows:0,recovery_ok:false,
            target_bps: if home{initial}else{initial.clamp(MIN_BPS, profile.bitrate_cap())},
            profile,
            window_started: now,
            last_increase: now,
            last_feedback: None,
            packets: 0,
            damaged_frames: 0,healthy_window:[0;5],healthy_count:0,peak_healthy:0,saved_hint,
        }
    }

    pub(crate) fn observe_link(&mut self,bps:u32,healthy:bool){
        if !healthy || !(2_500_000..=16_000_000).contains(&bps){self.healthy_count=0;return;}
        self.healthy_window.rotate_left(1);self.healthy_window[4]=bps;
        self.healthy_count=(self.healthy_count+1).min(5);
        if self.healthy_count==5{let avg=(self.healthy_window.iter().map(|v|*v as u64).sum::<u64>()/5) as u32;self.peak_healthy=self.peak_healthy.max(avg);}
    }
    pub(crate) fn packet_received(&mut self) {
        self.packets = self.packets.saturating_add(1);
    }

    pub(crate) fn frame_damaged(&mut self, count: u64) {
        self.damaged_frames = self.damaged_frames.saturating_add(count);
    }

    /// Called from the RTC worker at frame/packet cadence, never from the UI.
    /// Returns feedback only periodically or after a meaningful congestion change.
    pub(crate) fn sample(&mut self, now: Instant) -> Option<u32> {
        if self.packets == 0 && (self.home || self.last_feedback.is_none()) {
            return None;
        }
        let mut changed = false;
        if self.home{
            if now.saturating_duration_since(self.window_started)>=Duration::from_secs(1){
                let bad=self.damaged_frames>=2||self.home_pressure;
                let clean=self.damaged_frames<2&&!self.home_pressure;
                let next=crate::streaming::policy::home_b422_next_bps(self.target_bps,self.profile.bitrate_cap(),bad,clean,now.saturating_duration_since(self.last_increase).as_secs());
                changed=next!=self.target_bps;
                if bad||!clean||changed{self.last_increase=now;}
                if changed{crate::diagnostics::home_bitrate_change(self.target_bps,next,self.damaged_frames,self.home_pressure);}
                self.target_bps=next;self.packets=0;self.damaged_frames=0;self.home_pressure=false;self.window_started=now;
            }
        }else if now.duration_since(self.window_started) >= WINDOW {
            // Multiple bad frames in a short window are stronger evidence than
            // one lost packet, which NACK may already be repairing.
            let severe=self.cloud_severe||self.damaged_frames>=6||self.packets==0;
            let before=self.target_bps;
            let clean=self.damaged_frames==0 && self.packets>0 && !self.cloud_pressure;
            if clean && self.recovery_ok && now.duration_since(self.window_started)<Duration::from_secs(2) {
                self.recovery_windows=self.recovery_windows.saturating_add(1);
            } else { self.recovery_windows=0; }
            if self.damaged_frames >= 2 || self.cloud_pressure || severe {
                if let Some(at)=self.pressure_reading.take(){self.used_reading=Some(at);}
                let reduced = crate::streaming::policy::cloud_b456_reduce(self.target_bps,MIN_BPS,severe);
                changed = reduced != self.target_bps;
                if changed{crate::diagnostics::step("b456_bitrate",if severe{"SEVERE_REDUCE"}else{"PRESSURE_REDUCE"});}
                self.target_bps = reduced;
                self.last_increase = now;
            } else if self.recovery_windows>=10 && self.target_bps<self.profile.starting_bitrate() {
                // Probe only back to the profile's normal starting rate. Above
                // that keep the original 30-second climb and negotiated cap.
                self.target_bps=(self.target_bps+1_000_000)
                    .min(self.profile.starting_bitrate()).min(self.profile.bitrate_cap());
                changed=self.target_bps!=before;
                self.last_increase=now;
            } else if self.damaged_frames == 0
                && now.duration_since(self.last_increase) >= CLEAN_INCREASE_INTERVAL {
                let increased = self.target_bps.saturating_add(CLEAN_INCREASE_STEP_BPS).min(self.profile.bitrate_cap());
                changed = increased != self.target_bps;
                self.target_bps = increased;
                self.last_increase = now;
            }
            if changed {
                self.recovery_windows=0;
                crate::diagnostics::cloud_rate(before,self.target_bps,self.packets,self.damaged_frames,self.cloud_pressure,self.cloud_severe);
            }
            self.packets = 0;
            self.damaged_frames = 0;
            self.cloud_pressure=false;self.cloud_severe=false;
            self.window_started = now;
        }
        if changed || self.last_feedback.is_none_or(|last|
            now.duration_since(last) >= FEEDBACK_INTERVAL) {
            self.last_feedback = Some(now);
            Some(self.target_bps)
        } else {
            None
        }
    }

    pub(crate) fn current_mbps(&self) -> f32 {
        self.target_bps as f32 / 1_000_000.0
    }
}

impl Drop for AdaptiveBitrate{
    fn drop(&mut self){
        if cfg!(test) || self.home || self.peak_healthy==0{return;}
        let hint=crate::streaming::policy::bounded_link_hint(self.profile.starting_bitrate(),self.profile.bitrate_cap(),self.peak_healthy.saturating_add(500_000));
        let _=std::fs::write(hint_path(self.profile),hint.to_string());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_ice_sample_cannot_halve_twice_but_new_damage_still_can() {
        let mut c=AdaptiveBitrate::with_profile(StreamProfile::Quality);
        let t=c.window_started;
        c.target_bps=13_000_000;
        for second in 1..=3 {
            let at=t+Duration::from_secs(second);
            c.packet_received();
            if second==3 {c.frame_damaged(6);}
            for now in [at-Duration::from_millis(350),at] {
                c.observe_cloud_pressure(now,false,Some((t,724_744)),500,false);
            }
            c.sample(at);
            assert_eq!(c.target_bps,if second==3{3_250_000}else{6_500_000});
        }
    }
    #[test]
    fn fresh_pressure_still_cuts_and_stale_reading_cannot_start_a_cut() {
        let mut c=AdaptiveBitrate::with_profile(StreamProfile::Quality);
        let t=c.window_started;
        for second in 1..=3 {
            let at=t+Duration::from_secs(second);
            let sample=if second==1{t-Duration::from_secs(5)}else{at-Duration::from_millis(500)};
            c.packet_received();
            for now in [at-Duration::from_millis(350),at] {
                c.observe_cloud_pressure(now,false,Some((sample,400_000)),500,false);
            }
            c.sample(at);
            assert_eq!(c.target_bps,[6_000_000,3_000_000,2_500_000][second as usize-1]);
        }
    }
    #[test]
    fn fast_recovery_requires_ten_healthy_windows_and_stops_at_start_rate() {
        let mut c=AdaptiveBitrate::with_profile(StreamProfile::Quality);
        let t=c.window_started;
        c.target_bps=2_500_000;
        for second in 1..=74 {
            let at=t+Duration::from_secs(second);
            c.packet_received();
            c.observe_cloud_pressure(at,false,Some((at,25_000)),500,second==5);
            c.sample(at);
            let expected=match second {1..=14=>2_500_000,15..=24=>3_500_000,25..=34=>4_500_000,35..=44=>5_500_000,_=>6_000_000};
            assert_eq!(c.target_bps,expected);
        }
    }
    #[test]
    fn never_requests_more_than_15mbps_720p_budget() {
        let start = Instant::now();
        let mut control = AdaptiveBitrate::new();
        assert_eq!(control.sample(start), None);
        control.packet_received();
        assert_eq!(control.sample(start), Some(START_BPS));
        for i in 1..16 {
            control.frame_damaged(3);
            control.packet_received();
            let rate = control.sample(start + WINDOW * i);
            if let Some(rate) = rate { assert!((MIN_BPS..=MAX_BPS).contains(&rate)); }
        }
        assert!(control.target_bps >= MIN_BPS);
        assert!(control.target_bps <= START_BPS);
    }
    #[test]
    fn reaches_15mbps_without_ever_exceeding_it_on_clean_stream() {
        let start = Instant::now();
        let mut control = AdaptiveBitrate::with_profile(StreamProfile::Quality);
        for i in 0..=100 {
            control.packet_received();
            let now = start + Duration::from_secs(i * 3);
            let _ = control.sample(now);
            assert!((MIN_BPS..=MAX_BPS).contains(&control.target_bps));
        }
        assert_eq!(control.target_bps, 15_000_000);
    }
    #[test]
    fn recovers_gradually_after_clean_period() {
        let mut control = AdaptiveBitrate::new();
        // Use the controller's own epoch: otherwise the first simulated
        // second can end just before the first damage window closes.
        let start = control.window_started;
        control.packet_received();
        let _ = control.sample(start);
        control.frame_damaged(4);
        control.packet_received();
        let _ = control.sample(start + WINDOW);
        let low = control.target_bps;
        for i in 2..10 {
            control.packet_received();
            let _ = control.sample(start + WINDOW * i);
        }
        assert!(low<START_BPS);
        assert_eq!(control.target_bps,low);
        control.packet_received();
        control.sample(start+WINDOW*31);
        assert_eq!(control.target_bps,low+CLEAN_INCREASE_STEP_BPS);
        assert!(control.target_bps <= MAX_BPS);
    }
}
