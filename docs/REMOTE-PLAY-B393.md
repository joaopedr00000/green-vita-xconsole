# B393 — 0.3.9-beta.2, Remote Play only
Parent: official B386 d6fdc2dec037aaf34a9b4d4e28734bd34c65f829. No B392 cloud catch-up or global telemetry. Explicit is_home set solely on StreamKind::Home. Cloud uses B386 RTP policy, feed_wait_us, original bitrate decisions and original persisted hint path. The app is rebuilt, so behavioral equivalence is intended and tested by policy guards, not byte-identical binary or proof of hardware equivalence.

B386 home log: 3187 verified frames/60s; 59.295ms mean, 112.591ms P95, 239.672ms P99, 936.041ms maximum. 27456 matched reported window frames, 5353 pulls/5351 pictures/no pull errors, 49 rate-limited FULL_WAIT_IDR logs; last counters 860 video drops, 427 audio drops, 187 expired missing; requested bitrate reached 2.5 Mbps, sometimes received more. RTT last cumulative avg 12.911ms, sampled peak 74.712ms. Queue snapshots reached 82.526ms. 

Home-only:
- Bounded REMB initial <=3.5 Mbps; evaluate 1s windows, reduce 25% to 1.8 Mbps on multiple damaged frames or queue/jitter/RTT pressure, increase 0.5 Mbps after 30s clean; no cloud hint reads/writes from home. Feedback is not a guaranteed encoder limit.
- B416-inspired incomplete-frame grace extension 24–32ms when missing packets/jitter or within 1s of pressure. Preserve any larger existing profile grace; no global buffer increase. Existing NACK and held-frame cap unchanged. This is not real NACK validation.
- 60fps inter-submit floor 15->12ms only after warmup, confirmed cadence, >=3 pending AUs, >=50ms queue age, not IDR. Experimental, not demonstrated by B416. 30fps home only 60% floor under >=2 queue and >=66.666ms age, confirmed cadence, no IDR. Existing decoder reference ordering, PTS, resync, and speculative pulls unchanged.
- Retry keyframe requests after 750ms post-startup stall only while waiting for IDR with recent RTP, existing cooldown/4s/8s watchdog unchanged. No audio changes, no clocks, format or textures changes. 
- Logs b393_home_reorder, b393_home_bitrate, b393_home_catchup, home_recovery. Manual test-only VPK; no publishing release or updater package. Compare home at same game/network/profile, xCloud control. Hardware testing required.
