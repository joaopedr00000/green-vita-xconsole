//! Bounded playback policies, independent of Vita hardware.
/// Fixed universal synchronization policy for all streaming quality profiles.
pub const UNIVERSAL_LATENCY_MODE:u8=2;
#[cfg(test)]
mod latency_default_tests{
    use super::*;
    #[test]fn universal_mode_is_extreme(){assert_eq!(UNIVERSAL_LATENCY_MODE,2);}
}
pub fn pcm_cap_ms(target: u32) -> u32 { target.clamp(50,110) + 50 }
pub fn retry_delay_ms(failures: u32) -> u64 { (100u64 << failures.saturating_sub(1).min(3)).min(800) }
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn caps_leave_audio_headroom() { assert_eq!(pcm_cap_ms(50),100); assert_eq!(pcm_cap_ms(110),160); assert_eq!(pcm_cap_ms(u32::MAX),160); }
    #[test] fn retry_is_bounded() { assert_eq!(retry_delay_ms(1),100); assert_eq!(retry_delay_ms(u32::MAX),800); }
}

/// Presentation-only recovery; never skips compressed references. The
/// previous tiers remain for all rates. At >=50fps allow a moderate recovery
/// with a single newer queued unit, provided the current AU is already late.
pub fn catch_up_wait_ms(age_us:u64,remaining:usize,source_duration_us:Option<u64>)->u64{
    if remaining>=2 {
        if age_us>=45_000{return 2;}
        if age_us>=30_000{return 8;}
    }
    let fast_stream=source_duration_us.is_some_and(|d|(8_000..=20_000).contains(&d));
    if fast_stream && remaining>=1 && age_us>=25_000{return 8;}
    67
}
#[cfg(test)]
mod video_tests{
    use super::*;
    #[test]fn recovery_preserves_normal_pacing_and_old_tiers(){
        assert_eq!(catch_up_wait_ms(100_000,0,Some(16_667)),67);
        assert_eq!(catch_up_wait_ms(100_000,1,Some(33_333)),67);
        assert_eq!(catch_up_wait_ms(100_000,1,None),67);
        assert_eq!(catch_up_wait_ms(29_999,5,Some(33_333)),67);
        assert_eq!(catch_up_wait_ms(30_000,2,None),8);
        assert_eq!(catch_up_wait_ms(45_000,2,Some(16_667)),2);
    }
    #[test]fn high_fps_single_newer_frame_recovers_moderately(){
        assert_eq!(catch_up_wait_ms(24_999,1,Some(16_667)),67);
        assert_eq!(catch_up_wait_ms(25_000,1,Some(16_667)),8);
        assert_eq!(catch_up_wait_ms(25_000,1,Some(20_001)),67);
        assert_eq!(catch_up_wait_ms(60_000,1,Some(0)),67);
    }
}

/// A static overlay can reuse prepared geometry for at most 250ms.
pub fn reuse_overlay(age_ms:u64)->bool{age_ms<250}
#[cfg(test)]
mod overlay_tests{
    use super::*;
    #[test]fn overlay_refresh_is_bounded(){assert!(reuse_overlay(0));assert!(reuse_overlay(249));assert!(!reuse_overlay(250));assert!(!reuse_overlay(u64::MAX));}
}

/// Adaptive output waits affect only a pending, not-yet-displayed texture.
/// The compressed AU order and capacity are unchanged.
pub fn experimental_texture_wait_ms(mode:u8,age_us:u64,remaining:usize,source_duration_us:Option<u64>)->u64{
    let baseline=catch_up_wait_ms(age_us,remaining,source_duration_us);
    if mode==0{return baseline;}
    let fast=source_duration_us.is_some_and(|d|(8_000..=20_000).contains(&d));
    if mode>=2 && ((fast && age_us>=16_000)||(remaining>=1 && age_us>=33_000)){return baseline.min(2);}
    if fast && remaining>=1 && age_us>=18_000{return baseline.min(4);}
    baseline
}
/// Minimum interval before an early wake, relative to the last presentation.
/// This is CPU-side scheduling, not a claim about panel vblank or scanout.
pub fn early_wake_gap_us(mode:u8,source_fps:Option<f64>)->Option<u64>{
    if mode==0{return None;}
    let fast=source_fps.is_some_and(|f|f.is_finite()&&(50.0..=125.0).contains(&f));
    Some(if mode>=2{if fast{10_000}else if source_fps.is_some_and(|f|f.is_finite()&&(24.0..=35.0).contains(&f)){12_000}else{14_000}}else if fast{14_000}else{16_000})
}
pub fn late_wait_us(mode:u8,fast:bool)->u64{
    if !fast || mode==0{0}else if mode>=2{0}else{2_000}
}
#[cfg(test)]
mod latency_lab_tests{
    use super::*;
    #[test]fn classic_matches_release(){
        for age in [0,16_000,18_000,25_000,45_000,100_000]{for remaining in 0..6{for duration in [None,Some(16_667),Some(33_333)]{
            assert_eq!(experimental_texture_wait_ms(0,age,remaining,duration),catch_up_wait_ms(age,remaining,duration));
        }}}
        assert_eq!(early_wake_gap_us(0,Some(60.0)),None);
    }
    #[test]fn adaptive_avoids_single_frame_replacement(){
        assert_eq!(experimental_texture_wait_ms(1,20_000,0,Some(16_667)),67);
        assert_eq!(experimental_texture_wait_ms(1,18_000,1,Some(16_667)),4);
        assert_eq!(experimental_texture_wait_ms(1,18_000,1,Some(33_333)),67);
    }
    #[test]fn extreme_is_bounded_and_only_for_stale_work(){
        assert_eq!(experimental_texture_wait_ms(2,15_999,0,Some(16_667)),67);
        assert_eq!(experimental_texture_wait_ms(2,16_000,0,Some(16_667)),2);
        assert_eq!(experimental_texture_wait_ms(2,33_000,1,Some(33_333)),2);
        assert_eq!(experimental_texture_wait_ms(2,33_000,0,Some(33_333)),67);
    }
    #[test]fn pacing_limits(){
        assert_eq!(early_wake_gap_us(1,Some(59.94)),Some(14_000));
        assert_eq!(early_wake_gap_us(2,Some(60.0)),Some(10_000));
        assert_eq!(early_wake_gap_us(1,Some(30.0)),Some(16_000));assert_eq!(early_wake_gap_us(2,Some(30.0)),Some(12_000));assert_eq!(early_wake_gap_us(2,None),Some(14_000));
        assert_eq!(late_wait_us(2,false),0);
        assert_eq!(late_wait_us(1,true),2000);
    }
}

pub fn audio_start_ms(mode:u8,baseline:u32)->u32{if mode==2{baseline.saturating_sub(20).max(40)}else{baseline}}
pub fn audio_floor_ms(mode:u8,baseline:u32)->u32{if mode==2{baseline.saturating_sub(30).max(40)}else{baseline}}
pub fn audio_next_target_ms(current:u32,floor:u32,stable:bool,low_water_ms:u32)->u32{
    if !stable || low_water_ms<20{return current;}current.saturating_sub(5).max(floor)
}
pub fn nack_grace_ms(mode:u8,unrequested_age_us:u64,samples:u64)->u64{
    if mode!=2 || samples<16{return 12;}
    (unrequested_age_us.saturating_add(3_000).div_ceil(1000)).clamp(12,18)
}
#[cfg(test)]
mod refinements{
    use super::*;
    #[test]fn audio_headroom(){assert_eq!(audio_start_ms(2,80),60);assert_eq!(audio_floor_ms(2,80),50);assert_eq!(audio_start_ms(0,80),80);assert_eq!(audio_next_target_ms(60,50,true,19),60);assert_eq!(audio_next_target_ms(60,50,true,20),55);assert_eq!(audio_next_target_ms(50,50,true,30),50);assert_eq!(audio_next_target_ms(60,50,false,30),60);}

    #[test]fn nack_bounds(){assert_eq!(nack_grace_ms(2,15000,15),12);assert_eq!(nack_grace_ms(0,15000,100),12);assert_eq!(nack_grace_ms(2,100,100),12);assert_eq!(nack_grace_ms(2,11100,100),15);assert_eq!(nack_grace_ms(2,100000,100),18);}
}

/// Very small rate correction only with excess queued audio. Preserve a
/// generous deadband and never accelerate startup or an underrun recovery.
pub fn audio_rate_trim_frames(mode:u8,started:bool,queued_ms:u32,target_ms:u32,frames:usize)->usize {
    if mode!=2 || !started || queued_ms<target_ms.saturating_add(8) || frames<128{return 0;}
    let percent=if queued_ms>=target_ms.saturating_add(20){2}else{1};
    frames.saturating_mul(percent)/100
}
/// In-place stereo-preserving interpolation. Read positions never precede
/// write positions. Keep both endpoints, no allocation and no packet deletion.
pub fn shorten_stereo_pcm(samples:&mut Vec<i16>,trim_frames:usize)->usize{
    let frames=samples.len()/2;
    if samples.len()%2!=0 || frames<2 || trim_frames==0 || trim_frames>frames/50{return 0;}
    let out=frames-trim_frames;
    if out<2{return 0;}
    let denom=(out-1) as i64;
    for i in 0..out {
        let pos=(i as i64)*(frames-1) as i64;
        let j=(pos/denom) as usize;
        let fraction=pos%denom;
        let next=(j+1).min(frames-1);
        for ch in 0..2 {
            let a=i64::from(samples[j*2+ch]);let b=i64::from(samples[next*2+ch]);
            samples[i*2+ch]=((a*(denom-fraction)+b*fraction)/denom) as i16;
        }
    }
    samples.truncate(out*2);
    trim_frames
}
#[cfg(test)]
mod audio_trim_tests{
    use super::*;
    #[test]fn trim_is_bounded_and_uses_headroom(){
        assert_eq!(audio_rate_trim_frames(2,true,67,60,960),0);
        assert_eq!(audio_rate_trim_frames(2,true,68,60,960),9);
        assert_eq!(audio_rate_trim_frames(2,true,79,60,960),9);
        assert_eq!(audio_rate_trim_frames(2,true,80,60,960),19);
        assert_eq!(audio_rate_trim_frames(2,false,100,60,960),0);
        assert_eq!(audio_rate_trim_frames(0,true,100,60,960),0);
    }
    #[test]fn interpolation_preserves_stereo_and_endpoints(){
        let mut s:Vec<i16>=(0..1000i16).flat_map(|i|[i,-i]).collect();
        assert_eq!(shorten_stereo_pcm(&mut s,20),20);
        assert_eq!(s.len(),1960);assert_eq!(&s[..2],&[0,0]);assert_eq!(&s[s.len()-2..],&[999,-999]);
        assert!(s.chunks_exact(2).all(|p|p[0]==-p[1]));
        assert_eq!(shorten_stereo_pcm(&mut s,100),0);
    }
}

/// Refill only with a complete negotiated device period; no claim about DAC state.
pub fn audio_refill_sufficient(queued_bytes:u32,period_bytes:u32)->bool{period_bytes>0 && queued_bytes>=period_bytes}
#[cfg(test)]
mod audio_refill_tests{
    use super::*;
    #[test]fn period_required(){assert!(!audio_refill_sufficient(0,4096));assert!(!audio_refill_sufficient(4095,4096));assert!(audio_refill_sufficient(4096,4096));assert!(audio_refill_sufficient(8192,4096));assert!(!audio_refill_sufficient(4096,0));}
}

/// Find a target not owned by the renderer or the pending picture.
pub fn free_texture(count:usize,displayed:Option<usize>,pending:Option<usize>)->Option<usize>{(0..count).find(|i|Some(*i)!=displayed && Some(*i)!=pending)}
#[cfg(test)]mod triple_tests{use super::*;#[test]fn independent_targets(){assert_eq!(free_texture(3,Some(0),Some(1)),Some(2));assert_eq!(free_texture(2,Some(0),Some(1)),None);assert_eq!(free_texture(2,Some(0),None),Some(1));}}

pub fn valid_plc_duration(frames:usize)->bool{matches!(frames,120|240|480|960|1920|2880)}
pub fn plc_packet_count(previous:u32,current:u32,frames:usize,missing:u16)->usize{
    if missing==0 || !valid_plc_duration(frames){return 0;}
    let delta=current.wrapping_sub(previous) as usize;
    if delta<=frames || delta>frames*3 || delta%frames!=0{return 0;}
    (delta/frames-1).min(missing as usize)
}
/// Peak-limited optional gain; no clipping and no change at 100%.
pub fn apply_audio_gain(pcm:&mut [i16],percent:u32){
    let percent=percent.clamp(100,150);
    if percent==100{return;}
    let peak=pcm.iter().map(|s|i32::from(*s).unsigned_abs()).max().unwrap_or(0).max(1);
    let gain=(percent*256/100).min(32767*256/peak);
    for s in pcm{*s=(i32::from(*s)*gain as i32/256).clamp(-32768,32767) as i16;}
}
#[cfg(test)]mod direct_audio_tests{
    use super::*;
    #[test]fn plc_only_confirmed_short_loss(){assert_eq!(plc_packet_count(1000,2920,960,1),1);assert_eq!(plc_packet_count(1000,3880,960,2),2);assert_eq!(plc_packet_count(1000,3880,960,0),0);assert_eq!(plc_packet_count(1000,12000,960,5),0);assert_eq!(plc_packet_count(u32::MAX-959,960,960,1),1);assert_eq!(plc_packet_count(1000,2000,441,2),0);}
    #[test]fn gain_peak_safe(){let mut s=[1000,-1000,30000,-32768];apply_audio_gain(&mut s,150);assert!(s[2]<=30000);assert!(s[3]>=-32768);let mut quiet=[1000,-1000];apply_audio_gain(&mut quiet,150);assert_eq!(quiet,[1500,-1500]);}
}

/// Warm-start hint limited to two Mbps over the ordinary startup rate.
pub fn bounded_link_hint(start:u32,cap:u32,hint:u32)->u32{hint.max(start).min(start.saturating_add(2_000_000)).min(cap)}
#[cfg(test)]mod hint_tests{use super::*;#[test]fn bounded(){assert_eq!(bounded_link_hint(6_000_000,15_000_000,0),6_000_000);assert_eq!(bounded_link_hint(6_000_000,15_000_000,u32::MAX),8_000_000);assert_eq!(bounded_link_hint(6_000_000,6_000_000,9_000_000),6_000_000);}}

// Shorten only the waiting window for healthy low-latency streams. Keep full
// recovery grace on known loss, keyframe recovery or rising jitter.
pub fn adaptive_reorder_grace_ms(base:u64,mode:u8,low_latency:bool,jitter_us:u64,recovering:bool)->u64{
    if mode>=2 && low_latency && !recovering && jitter_us<=4_000 { (8+jitter_us/500).clamp(8,16).min(base) } else {base}
}
#[cfg(test)] mod adaptive_reorder_tests{use super::*;#[test]fn safe_bounds(){assert_eq!(adaptive_reorder_grace_ms(16,2,true,0,false),8);assert_eq!(adaptive_reorder_grace_ms(18,2,true,4000,false),16);assert_eq!(adaptive_reorder_grace_ms(24,2,true,5000,false),24);assert_eq!(adaptive_reorder_grace_ms(16,2,true,0,true),16);assert_eq!(adaptive_reorder_grace_ms(32,2,false,0,false),32);}}


pub fn rtt_nack_grace_ms(base:u64,jitter:u64,rtt:Option<u64>,recovering:bool)->u64{
 if recovering||jitter>4000{return base;}
 match rtt{Some(1..=60_000)=>base.min((4+jitter.div_ceil(1000)).clamp(4,8)),_=>base}
}
#[cfg(test)]mod b412_tests{use super::*;#[test]fn fresh_rtt_and_jitter_only(){assert_eq!(rtt_nack_grace_ms(12,1000,Some(24000),false),5);assert_eq!(rtt_nack_grace_ms(12,5000,Some(24000),false),12);assert_eq!(rtt_nack_grace_ms(12,0,None,false),12);assert_eq!(rtt_nack_grace_ms(12,0,Some(24000),true),12);assert_eq!(rtt_nack_grace_ms(12,0,Some(100000),false),12);}}

// Remote Play only. REMB is a request, not a guaranteed bitrate cap.
pub fn home_initial_bps(start:u32,cap:u32)->u32{start.min(3_500_000).min(cap)}
pub fn home_next_bps(current:u32,cap:u32,bad:bool,clean:bool,clean_secs:u64)->u32{
 if bad{(current.saturating_mul(3)/4).max(1_800_000).min(cap)}
 else if clean&&clean_secs>=30{current.saturating_add(500_000).min(cap)}
 else{current}
}
pub fn home_keyframe_due(waiting:bool,stalled:bool,recent_rtp:bool)->bool{recent_rtp&&stalled&&waiting}
pub fn keyframe_due(deferred:&mut bool,requested:bool,waiting:bool,ready:bool,cooldown_elapsed:bool)->bool{
    *deferred=waiting && (*deferred || requested);
    if !ready || !cooldown_elapsed || !(requested || *deferred) {return false;}
    *deferred=false;
    true
}
#[cfg(test)]
#[test]
fn defer_until_prepared_and_cancel_on_independent_idr() {
    let mut pending=false;
    assert!(!keyframe_due(&mut pending,true,true,false,true));
    assert!(!keyframe_due(&mut pending,false,true,true,false));
    assert!(keyframe_due(&mut pending,false,true,true,true));
    assert!(!keyframe_due(&mut pending,false,true,true,true));
    assert!(!keyframe_due(&mut pending,true,true,false,true));
    assert!(!keyframe_due(&mut pending,false,false,true,true));
    assert!(!keyframe_due(&mut pending,false,true,true,true));
    assert!(keyframe_due(&mut pending,true,false,true,true));
}
#[cfg(test)]mod home_policy_tests{
 use super::*;
 #[test]fn rate_bounds_and_recovery(){
 assert_eq!(home_initial_bps(6_000_000,6_000_000),3_500_000);
 assert_eq!(home_next_bps(3_500_000,6_000_000,true,false,0),2_625_000);
 assert_eq!(home_next_bps(2_000_000,6_000_000,true,false,0),1_800_000);
 assert_eq!(home_next_bps(1_800_000,6_000_000,true,false,0),1_800_000);
 assert_eq!(home_next_bps(2_500_000,6_000_000,false,true,29),2_500_000);
 assert_eq!(home_next_bps(2_500_000,6_000_000,false,true,30),3_000_000);
 assert_eq!(home_next_bps(5_800_000,6_000_000,false,true,30),6_000_000);
 }
 #[test]fn no_spurious_idle_requests(){
 assert!(!home_keyframe_due(true,true,false));assert!(!home_keyframe_due(false,false,true));
 assert!(!home_keyframe_due(true,false,true));assert!(!home_keyframe_due(false,true,true));assert!(home_keyframe_due(true,true,true));
 }
}

// B392 / B416: extend only Remote Play's incomplete-frame window under
// pressure. A healthy link retains the original profile; Quality may already
// request more than 32ms, so do not silently narrow that existing policy.
// The modeled 20ms retransmit was NOT a measurement of real RTCP RTT.
pub fn home_reorder_grace_ms(base:u64,jitter:u64,rtt:Option<u64>,missing:bool,recent:bool)->u64{
 if !missing&&!recent&&jitter<5_000{return base;}
 let mut extra=24u64;
 if jitter>=10_000{extra=32;}
 if missing{if let Some(r)=rtt.filter(|v|*v>0){extra=extra.max((r.div_ceil(1000).saturating_add(8)).clamp(24,32));}}
 base.max(extra)
}
#[cfg(test)]mod b392_home_tests{
 use super::*;
 #[test]fn pressure_only_and_existing_profile(){
  assert_eq!(home_reorder_grace_ms(8,0,Some(100_000),false,false),8);
  assert_eq!(home_reorder_grace_ms(16,5_000,None,false,false),24);
  assert_eq!(home_reorder_grace_ms(16,0,None,true,false),24);
  assert_eq!(home_reorder_grace_ms(16,0,Some(20_000),true,false),28);
  assert_eq!(home_reorder_grace_ms(16,0,Some(90_000),true,false),32);
  assert_eq!(home_reorder_grace_ms(8,0,None,false,true),24);
  assert_eq!(home_reorder_grace_ms(16,10_000,None,false,false),32);
  assert_eq!(home_reorder_grace_ms(48,20_000,Some(100_000),true,true),48);
 }
}


// B394: explicit bounds for first-time RTP requests. No additional hold time.
pub fn integrity_fast_nack(since_us:Option<u64>,rtt_us:Option<u64>,jitter_us:u64)->bool{
 since_us.is_none_or(|v|v>=12_000)&&rtt_us.is_some_and(|v|(1..=60_000).contains(&v))&&jitter_us<=4_000
}
pub fn integrity_fresh_gap(age_us:u64)->bool{(6_000..=40_000).contains(&age_us)}
pub fn integrity_cloud_pressure(backlog:bool,rtt:Option<u64>,jitter:u64)->bool{backlog&&(jitter>=10_000||rtt.is_some_and(|v|v>=100_000))}

// RFC 6184 FU-A fragment shape only, not pixel validation. Leave other
// packet formats to the existing depacketizer. An incomplete fragmented NAL
// must not be submitted as a complete reference picture.
#[derive(Default)]
pub struct FuIntegrity{open:Option<u8>}
impl FuIntegrity{
 pub fn observe(&mut self,payload:&[u8])->bool{
  let Some(&header)=payload.first()else{return false;};
  if header&0x1f!=28{return self.open.is_none();}
  if payload.len()<2{return false;}
  let flags=payload[1];let start=flags&0x80!=0;let end=flags&0x40!=0;
  let kind=flags&0x1f;let key=(header&0xe0)|kind;
  if !(1..=23).contains(&kind)||flags&0x20!=0||(start&&end){return false;}
  if start{if self.open.is_some(){return false;}self.open=Some(key);true}
  else if self.open!=Some(key){false}
  else{if end{self.open=None;}true}
 }
 pub fn complete(&self)->bool{self.open.is_none()}
}
#[cfg(test)]mod b394_integrity_tests{
 use super::*;
 #[test]fn fast_nack_only_recent_new_gap_on_usable_link(){
  assert!(integrity_fast_nack(Some(12_000),Some(30_000),4_000));
  assert!(integrity_fast_nack(None,Some(1),0));
  assert!(!integrity_fast_nack(Some(11_999),Some(30_000),0));
  assert!(!integrity_fast_nack(None,None,0));
  assert!(!integrity_fast_nack(None,Some(60_001),0));
  assert!(!integrity_fast_nack(None,Some(30_000),4_001));
  for (v,ok) in [(0,false),(5999,false),(6000,true),(40000,true),(40001,false)]{assert_eq!(integrity_fresh_gap(v),ok);}
 }
 #[test]fn only_combined_pressure(){assert!(!integrity_cloud_pressure(false,Some(500_000),20_000));assert!(!integrity_cloud_pressure(true,Some(99_999),9999));assert!(integrity_cloud_pressure(true,Some(100_000),0));assert!(integrity_cloud_pressure(true,None,10_000));}
 #[test]fn complete_fu_and_single_nals(){
  let mut f=FuIntegrity::default();assert!(f.observe(&[0x7c,0x85,1]));assert!(!f.complete());assert!(f.observe(&[0x7c,0x05,2]));assert!(f.observe(&[0x7c,0x45,3]));assert!(f.complete());assert!(f.observe(&[0x61,1]));assert!(f.complete());
 }
 #[test]fn rejects_invalid_fragment_sequences(){
  let mut f=FuIntegrity::default();assert!(!f.observe(&[0x7c,0x45,1]));assert!(!f.observe(&[0x7c,0xc5,1]));assert!(!f.observe(&[0x7c]));assert!(f.observe(&[0x7c,0x85,1]));assert!(!f.observe(&[0x7c,0x41,1]));assert!(!f.observe(&[0x61,1]));assert!(!f.complete());
 }
}

 // B422: avoid treating local queue overflow or a single stale RTT as network congestion.
 pub fn home_b422_pressure(backlog:bool,jitter:u64,rtt:Option<u64>)->bool{
     jitter>=20_000 || (backlog && (jitter>=5_000 || rtt.is_some_and(|v|v>=100_000)))
 }
 pub fn home_b422_next_bps(current:u32,cap:u32,bad:bool,clean:bool,clean_secs:u64)->u32{
     if bad{(current.saturating_mul(4)/5).max(1_800_000).min(cap)}
     else if clean&&clean_secs>=8{current.saturating_add(250_000).min(cap)}
     else{current}
 }
 // A fast LAN can repair missing packets within a shorter hold, but unknown
 // or WAN paths keep the existing B393 bounds. Only incomplete frames wait.
 pub fn home_b422_reorder_ms(base:u64,jitter:u64,rtt:Option<u64>,missing:bool,recent:bool)->u64{
     if rtt.is_some_and(|v|(1..=10_000).contains(&v))&&jitter<=3_000{
         if missing||recent{base.max(24)}else{base.min(16)}
     }else{home_reorder_grace_ms(base,jitter,rtt,missing,recent)}
 }
 #[cfg(test)]mod b422_home_policy_tests{
     use super::*;
     #[test]fn isolated_rtt_and_local_queue_are_not_network_pressure(){
         assert!(!home_b422_pressure(false,1000,Some(250000)));
         assert!(!home_b422_pressure(true,1000,Some(4000)));
         assert!(home_b422_pressure(true,6000,Some(4000)));
         assert!(home_b422_pressure(false,20000,None));
     }
     #[test]fn feedback_recovers_in_small_steps(){
         assert_eq!(home_b422_next_bps(3500000,6000000,true,false,0),2800000);
         assert_eq!(home_b422_next_bps(1800000,6000000,true,false,0),1800000);
         assert_eq!(home_b422_next_bps(1800000,6000000,false,true,7),1800000);
         assert_eq!(home_b422_next_bps(1800000,6000000,false,true,8),2050000);
         assert_eq!(home_b422_next_bps(5900000,6000000,false,true,8),6000000);
     }
     #[test]fn measured_lan_only(){
         assert_eq!(home_b422_reorder_ms(32,1000,Some(4000),false,false),16);
         assert_eq!(home_b422_reorder_ms(32,1000,Some(4000),true,true),32);
        assert_eq!(home_b422_reorder_ms(12,1000,Some(4000),true,false),24);
        assert_eq!(home_b422_reorder_ms(16,1000,Some(4000),false,true),24);
        assert_eq!(home_b422_reorder_ms(48,1000,Some(4000),true,true),48);
         assert_eq!(home_b422_reorder_ms(32,1000,None,false,false),32);
         assert_eq!(home_b422_reorder_ms(32,1000,Some(50000),true,true),32);
     }
 }

 
// B456: cloud congestion can precede any decoder backlog. A high RTT alone
// must persist for the caller's 250 ms observation window.
pub fn cloud_b456_pressure(backlog:bool,rtt:Option<u64>,jitter:u64)->u8{
    if rtt.is_some_and(|v|v>=300_000)||jitter>=30_000{return 2;}
    if rtt.is_some_and(|v|v>=100_000)||jitter>=10_000||(backlog&&(jitter>=4_000||rtt.is_some_and(|v|v>=60_000))){return 1;}
    0
}
pub fn cloud_b456_reduce(current:u32,floor:u32,severe:bool)->u32{
    (if severe{current/2}else{current.saturating_mul(4)/5}).max(floor).min(current)
}
// Only hold on a real missing packet. Do not grow the clean path or hold
// hopeless repairs on a multi-second RTT; RTP still has bounded lookahead.
pub fn cloud_b456_reorder_ms(base:u64,jitter:u64,rtt:Option<u64>,missing:bool,recovering:bool)->u64{
    if !missing||recovering{return base;}
    let Some(rtt)=rtt.filter(|v|*v<=100_000)else{return base;};
    base.max((rtt/1_000).saturating_add(jitter/1_000).saturating_add(8).clamp(16,80))
}

// A gap can first become visible well after the first fragment landed.
// Give its NACK one short round trip, bounded from the original AU start.
pub fn cloud_repair_ms(base:u64, gap_at_ms:u64, rtt_us:Option<u64>, jitter_us:u64)->Option<u64>{
    let rtt=rtt_us.filter(|r|(1..=45_000).contains(r))?;
    if jitter_us>8_000 || gap_at_ms>=55 {return None;}
    Some(base.max((gap_at_ms+rtt.div_ceil(1000)+12).min(55)))
}

// Only a new reference loss after a previous recovery may advance a PLI.
// Keep 500 ms retries within a single outage and limit exceptions to one per 2 s.
pub fn accelerated_pli(new_loss:bool, since_pli_ms:u64, since_fast_ms:u64,
                       rtt_us:Option<u64>, jitter_us:u64)->bool{
    new_loss && (180..500).contains(&since_pli_ms) && since_fast_ms>=2_000
        && rtt_us.is_some_and(|r|(1..=45_000).contains(&r)) && jitter_us<=8_000
}

pub fn direct_after_paint(mode:u8, live:bool, cached:bool, holding:bool, textures_freed:bool)->bool{
    mode==2 && live && (cached||holding) && !textures_freed
}

#[cfg(test)]
mod b478_tests {
    use super::*;
    #[test]
    fn repair_deadline_uses_gap_time_once_and_keeps_existing_bounds(){
        assert_eq!(cloud_repair_ms(32,17,Some(20_000),500),Some(49));
        assert_eq!(cloud_repair_ms(32,31,Some(30_000),500),Some(55));
        assert_eq!(cloud_repair_ms(60,12,Some(30_000),500),Some(60));
        assert_eq!(cloud_repair_ms(32,55,Some(20_000),500),None);
        assert_eq!(cloud_repair_ms(32,17,Some(20_000),8001),None);
        for rtt in [None,Some(0),Some(45_001)]{
            assert_eq!(cloud_repair_ms(32,10,rtt,1000),None);
        }
    }
    #[test]
    fn pli_exception_requires_a_distinct_loss_and_a_healthy_link(){
        for (elapsed,allowed) in [(0,false),(179,false),(180,true),(410,true),(500,false)]{
            assert_eq!(accelerated_pli(true,elapsed,2000,Some(21_000),500),allowed);
        }
        assert!(!accelerated_pli(false,200,2000,Some(21_000),500));
        assert!(!accelerated_pli(true,200,1999,Some(21_000),500));
        assert!(!accelerated_pli(true,200,2000,None,500));
        assert!(!accelerated_pli(true,200,2000,Some(90_000),500));
        assert!(!accelerated_pli(true,200,2000,Some(21_000),9000));
    }
    #[test]
    fn reuse_only_valid_painted_geometry_during_live_playback(){
        assert!(direct_after_paint(2,true,true,false,false));
        assert!(direct_after_paint(2,true,false,true,false));
        assert!(!direct_after_paint(2,true,false,false,false));
        assert!(!direct_after_paint(2,true,true,false,true));
        assert!(!direct_after_paint(2,false,true,true,false));
        assert!(!direct_after_paint(1,true,true,false,false));
    }
}
#[cfg(test)]
mod b456_tests{
    use super::*;
    #[test]fn cloud_pressure_without_backlog(){
        assert_eq!(cloud_b456_pressure(false,Some(24_000),1_000),0);
        assert_eq!(cloud_b456_pressure(false,Some(120_000),1_000),1);
        assert_eq!(cloud_b456_pressure(false,Some(2_685_000),1_000),2);
        assert_eq!(cloud_b456_pressure(true,None,5_000),1);
    }
    #[test]fn bounded_reduction(){
        assert_eq!(cloud_b456_reduce(15_000_000,2_500_000,true),7_500_000);
        assert_eq!(cloud_b456_reduce(3_000_000,2_500_000,true),2_500_000);
        assert_eq!(cloud_b456_reduce(6_000_000,2_500_000,false),4_800_000);
    }
    #[test]fn hold_only_for_repairable_loss(){
        assert_eq!(cloud_b456_reorder_ms(16,2_000,Some(24_000),false,false),16);
        assert_eq!(cloud_b456_reorder_ms(16,2_000,Some(24_000),true,false),34);
        assert_eq!(cloud_b456_reorder_ms(16,20_000,Some(90_000),true,false),80);
        assert_eq!(cloud_b456_reorder_ms(16,2_000,Some(300_000),true,false),16);
        assert_eq!(cloud_b456_reorder_ms(16,2_000,Some(24_000),true,true),16);
    }
}

// B463: expedited first NACKs only on measured low-delay home links.
// Existing report limits and retry cadence remain unchanged.
pub fn home_b463_fast_nack(since_us:Option<u64>,rtt_us:Option<u64>,jitter_us:u64)->bool{
    rtt_us.is_some_and(|r|(1..=20_000).contains(&r))&&integrity_fast_nack(since_us,rtt_us,jitter_us)
}
#[cfg(test)]mod b463_home_tests{
    use super::*;
    #[test]fn expedited_nack_requires_measured_usable_link(){
        assert!(home_b463_fast_nack(None,Some(1403),438));
        assert!(home_b463_fast_nack(Some(12_000),Some(20_000),4_000));
        assert!(!home_b463_fast_nack(Some(11_999),Some(1403),438));
        assert!(!home_b463_fast_nack(None,None,438));
        assert!(!home_b463_fast_nack(None,Some(20_001),438));
        assert!(!home_b463_fast_nack(None,Some(1403),4_001));
    }
}

// B469: cap synchronous render wait, preserving frequent runtime servicing.
pub const NATIVE_RENDER_WAIT_MAX_US:u64=2_000;

// RC5: B469 improved mean and claim at 30 and 60 fps. Unknown cadence stays async.
pub fn native_render_wake_for_cadence(source_fps: Option<f64>) -> bool {
    source_fps.is_some_and(|fps| fps.is_finite() && ((24.0..=35.0).contains(&fps) || (50.0..=75.0).contains(&fps)))
}
#[cfg(test)]
mod rc5_render_wake_tests {
    use super::*;
    #[test]
    fn native_only_at_measured_30_or_60fps() {
        for fps in [24.0, 29.97, 30.0, 35.0, 50.0, 59.94, 60.0, 75.0] {
            assert!(native_render_wake_for_cadence(Some(fps)));
        }
        for fps in [0.0, 23.0, 35.01, 49.99, 75.01, 120.0, f64::NAN, f64::INFINITY] {
            assert!(!native_render_wake_for_cadence(Some(fps)));
        }
        assert!(!native_render_wake_for_cadence(None));
    }
}
