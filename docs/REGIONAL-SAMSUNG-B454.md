# B454 — combined regional and Samsung TV tester

Based on verified B452 and B453 builds, with RC2 B451 streaming policies unchanged. Artifact only; no release or direct-update package. Existing app ID GREENVITA; manual install replaces the existing app. Keep RC2 VPK for rollback. Updater disabled. Version 0.3.10-lab.12.

B452's regional compatibility and B453's TV profiles now operate together. Normal GSSV authentication with selected profile first. Exact 403 InvalidCountry only triggers the existing bounded regional compatibility retries, retaining the selected profile; unrelated failures are not retried by this mechanism. Server choice uses token-free HTTPS measurements of up to ten service-advertised endpoints, independently per offering. Not an actual media RTT measurement. Existing manual selection still takes precedence.

Default: Tizen 7 metadata, same as B453. To isolate regional connectivity if the Samsung experiment fails, create ux0:data/green-vita/b453-tv-profile.txt containing original, restart app. This retains B452 regional support and disables only Samsung identification. Other values: tizen7, tizen7-ua, tizen9. Delete file to restore default. A change requires full restart.

Test without VPN first, use an ordinary owned title to verify actual streaming, then test GTA VI only if legitimately owned and present in catalog. If needed repeat with VPN, keeping profile constant. Compare original and tizen7 to isolate regional versus device rejection. Send redacted B454 logs; look for b452_region_login, b452_region_probe, b452_region_selected, b453_tv_profile, b453_tv_session, and first decoded frame. Legacy diagnostic labels deliberately retained for comparison. No guarantee of regional or device compatibility; no new entitlement, hardware attestation or forced catalog entry. Service terms apply.

See REGIONAL-COMPATIBILITY-B452.md and B453 experiment documentation for individual implementation boundaries.