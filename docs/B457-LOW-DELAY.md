# B457 — native Mode80 Low Delay test
Base: B456 (85631308a68d842766323aa6f87281045c16e770). Credits: michalkrol and upstream contributors for the v0.5.46 discovery; no upstream renderer or decoder replacement.
- Public config 2 before the original internal config 2 and decode mode 0x80.
- Native low delay mode 2 after internal library initialization and before creation.
- Logs both native return codes. Nonzero low delay return retains B456 behavior; an accepted return must still be validated with PTS and playback.
- NV12, PHYCONT, split submit/get, Hybrid Pull, pacing, network/audio/input and existing diagnostics unchanged. Public decoder remains unchanged.
- To disable the experimental calls for an A/B run, create an empty file ux0:data/green-vita/b457-low-delay-off and restart the app. Remove the marker and restart to enable.
- Keep B456 VPK for rollback. If the hardware rejects decoder initialization or playback, use the marker and restart.
- Collect boot, session and benchmark files under ux0:data/green-vita/diagnostics-sessions/. Use the same game, bitrate, Wi-Fi and video settings; play at least 2 minutes per run and stop normally.
