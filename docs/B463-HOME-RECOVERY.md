# B463 — xHome recovery hotfix (test only)
Base: B461 RC3, not B462 scheduling experiment. No public release or OTA manifest change. Hybrid Pull, NV12 and decoder parameters unchanged. Cloud policy preserved.

Evidence: user ZIP has seven xHome sessions (B434/B451), not B461/B462. Longest B451 session: 2796 s; 16993 gaps, 15226 recovered/late, 2880 damaged assemblies, 299 queue rejections, 1207 keyframe requests, 318 resyncs. These counters do not establish causality. Benchmark pipeline means (unweighted windows): B434 72.345 ms, B451 45.692 ms. Not a controlled comparison.

Changes: preserve >=24 ms reorder grace under measured low-RTT loss; permit existing bounded expedited first NACK on measured xHome RTT <=20 ms and jitter <=4 ms; defer xHome PLI during decoder preparation and retain request until ready (clear if recovery already completed); separate local decoder faults from xHome bitrate damage. No extra retry budget or queue depth. Validate live xHome on real Vita and compare damage/min, PLI/min, resync/min, audio drops/min, p95 and p99 before release. Existing CI builds a test artifact, not an OTA release.
