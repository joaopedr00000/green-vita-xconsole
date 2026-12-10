# B453 — Samsung TV profile experiment

Based on the successfully published B451 RC2, not the independent B452 region experiment. Artifact-only build; no release, no direct update package. Same Title ID GREENVITA (manual install replaces the existing app); keep an RC2 VPK for rollback. Version 0.3.10-lab.11. Updater disabled.

On December 8, 2026 Microsoft and Samsung announced GTA VI streaming on selected Samsung TVs from 2021 onwards. Game ownership and supported cloud access remain required. This experiment tests public browser identification, not trusted device identity. It does not implement a native Samsung Xbox app, a new offering, XSTS modifications, attestation, entitlement changes, fabricated catalog entries, or resolution/decoder changes.

Sources:
- https://news.xbox.com/en-us/2026/12/08/grand-theft-auto-6-xbox-cloud-samsung-tvs-gta/
- https://news.samsung.com/us/grand-theft-auto-vi-now-playable-on-samsung-smart-tvs-no-console-required/
- https://www.samsung.com/us/tvs/gaming-hub/
- https://developer.samsung.com/browser/user-agent-string-format.html
- https://github.com/redphx/better-xcloud/wiki/User%E2%80%90Agent

Profile selected once per process. Default is Tizen 7 metadata (2023 QN90C representative). For comparison, create a plain-text file ux0:data/green-vita/b453-tv-profile.txt with one of:
- tizen7: 2023 public Samsung UA + experimental web device-info fields (Tizen, Samsung, QN90C), settings.osName=tizen.
- tizen7-ua: only the public Samsung UA, all other web metadata unchanged.
- tizen9: 2025 public Samsung UA + experimental web device-info fields (Tizen, Samsung, QN90F), settings.osName=tizen.
- original: original B451 RC2 path including the existing Xbox One experiment.
Restart completely after every change. Delete the file for default. Device-info field choices are hypotheses, not captures from a Samsung TV; official Samsung documentation confirms browser UA only. Existing web client offering and credentials remain unchanged. TV modes skip the console attempt to isolate the result. Remote Play unchanged. Actual render capability remains 720p H.264, 960x544 output; no 4K claims. No spoofing of hardware attestations.

Test a known owned ordinary cloud title first, then check whether GTA VI is in the returned catalog and whether it starts with an account that already owns it. Do not purchase the game solely for this experiment. If GTA VI is not offered or device authorization is denied, log the result; do not force a catalog entry or retry a denied session. Compare the four profiles by restarting. A successful token or session creation is not proof of a decoded frame. Diagnostic stages b453_tv_profile, b453_tv_login, b453_gta_catalog (known slug detection only), b453_gta_entitlement, catalog_allowed_device_types, b453_tv_launch, b453_tv_session, existing WebRTC first frame, and pipeline logs. No raw tokens should be shared. The test may fail if the service requires an authenticated device class; official supported device or Remote Play is the supported route. Terms and regional conditions apply.

Thanks to Samsung Developer documentation, Better xCloud/redphx, Day-OS and the testers.
