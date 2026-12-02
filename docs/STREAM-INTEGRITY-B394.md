# B394 — 0.3.9-beta.3 / test only

Parent B393 07e307c9853ce77d15fdfe3239e4e9c3da0dd0f3. No official release or update feed modification. New integrity changes are **cloud only**, Remote Play retains B393 policies.

- Existing RTP sequence/assembly deadlines unchanged. Validate FU-A fragment start/end and consistent NAL header, reject invalid/incomplete AUs. On established cloud stream's irrecoverably incomplete/invalid AU, conservatively treat unseen data as potential reference, invalidate generation, wait for compatible clean IDR. No claim that all lost AUs are references; may trade artifacts for freezes while waiting for IDR. Normal completed pictures unchanged.
- If compressed AU cannot acquire output texture, generation-tagged fault blocks further submissions to hardware in that generation, independent of overwriteable result mailbox. Receiver resyncs and requests IDR; preserve last good displayed image. No GPU fence added: actual GPU sampling completion not validated.
- Fresh unrequested gaps aged 6–40ms can be requested at >=12ms spacing on measured RTT <=60ms and jitter <=4ms. Old 35ms regular interval remains for repeated requests, existing tracker and report caps retained. No new reorder buffering. Server may not retransmit.
- Cloud retry PLI on confirmed 500ms post-startup stall while awaiting IDR and still receiving RTP, original global 500ms cooldown and 4s/8s watchdog unchanged.
- Existing 3s REMB reduction can also trigger after at least 250ms continuous combined decoder queue (>=4) and high RTT (>=100ms) or jitter (>=10ms). No new ceiling on healthy links, original 20% cut/minimum and ramp preserved. Server may ignore.
- No change to decoder pacing/pulls, textures, output format, VSync, audio, clocks, authentication or catalog. Normal scheduling has no added buffer or deliberate wait. CPU overhead and recovery freeze duration require hardware A/B test.
- Telemetry b394_integrity, b394_reference_loss, b394_texture_gap, b394_integrity_window, b394_integrity_pli, b394_integrity_bitrate.
- Unit tests cover fragment validity, request eligibility, pressure predicate; not live network/GPU or pixel integrity proof. VPK from Actions only.
