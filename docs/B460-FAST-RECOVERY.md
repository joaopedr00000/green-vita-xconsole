# B460 — fast recovery candidate
Based on B459 (5ec01f45e30f45818567731ba669b9d9c20b500c). Reference: michalkrol/green-vita v0.5.46, decoder.rs restart_in_place and worker.rs drain_decoder, upstream reports ~55ms vs ~208ms full rebuild. Credits to michalkrol and contributors. This adaptation uses our existing internal create API, not upstream's public create or renderer.
- Retain library/PHYCONT/frame memory/lease during instance-only restart. Reset all software state; clean IDR required. Full rebuild fallback on ordinary failure, poisoned lease remains fail-closed. Marker ux0:data/green-vita/b460-fast-recovery-off disables instance restart.
- Prioritize confirmed current-AU holes for first NACK at >=3ms, good measured cloud RTT/jitter only, 12ms minimum report spacing and existing 35ms retry cadence.
- Cloud PLI cooldown 300ms only while waiting and decoder ready. Keep ready gate, no decode-through corrupt references, no unvalidated flush, no IDR buffering or parallel PLI yet.
- Continuous same-cadence 60s benchmarks; first warm-up 10s, later windows reuse buffers. Gap metrics and original timestamps preserved.
- No changes to Hybrid Pull, low-delay initialization, early NV12 renderer, bitrate, audio or existing reorder lookahead. Test real packet loss and 30/60fps. Logs in ux0:data/green-vita/diagnostics-sessions/.
