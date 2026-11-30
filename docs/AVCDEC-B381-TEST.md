# 0.3.8-beta.1 / B381 (Actions artifact only)
Stable 0.3.7 remains unchanged. 720p input/544p BGR565 output/CDRAM-first/audio/legacy engine unchanged. 
B411: global recovery above 2 pictures unchanged; probe one-picture retention at confirmed 30fps after 32 AUs, delays 8/12/5ms, exponential 8/16/32/64 AU backoff, retry after 2 on success. One attempt per real AU, queue and deadline budget, free texture, exact PTS and generation checks. Mild 85% 30fps catch-up only if >=2 queued and AU age >=66.666ms. Rate-limit repetitive lag/empty diagnostics to 2s, aggregate probe counters.
B412: early first NACK 4–8ms only fresh ICE RTT <=60ms and jitter <=4ms, ordinary recovery otherwise; expire held future RTP at existing deadline even absent a subsequent packet, flush feedback same pump. No arbitrary compressed-AU discard.
B413: CPU render wake gap 12ms rather than 14 at confirmed 24–35fps. No native GXM replacement or VSync override.
B414: integrated test artifact, host policy tests. Separate hardware lab VPKs not yet made. No release job. Compare stable and B381 at 30/60fps, same game/network, 60s HUD benchmark; send logs b381 and rotations. No guaranteed improvements until physical tests.
