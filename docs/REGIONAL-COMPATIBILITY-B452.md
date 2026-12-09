# B452 — Regional compatibility tester (not a release)

Experimental build based on RC2 B451. No publication or direct-update package. Existing app ID GREENVITA: manually installing replaces the currently installed app; back up settings and login data, and keep the RC2 VPK for manual rollback. Version 0.3.10-lab.10; updater disabled for build 452.

Normal GSSV authentication first. Only a JSON InvalidCountry code with HTTP 403 can trigger the two bounded regional-header retries (Poland, then Brazil), using public examples reported in https://github.com/Day-OS/green-vita/issues/2 and inspired by Better xCloud. No proxy, no account-region change, no device-code modification, no retries of unrelated account/entitlement/device denials. Requests stay on the fixed Microsoft GSSV origins, redirects disabled. All required token offerings retain their own credentials.

Cloud host selection uses up to ten service-advertised valid origins, two token-free HTTPS HEAD observations per host, average plus spread. Each offering is ranked independently; default fallback on no measurements; an existing valid manual selection takes precedence. These are endpoint HTTPS response measurements, not media RTT, and do not guarantee the physically nearest data centre. Existing regional mismatch recovery remains. Remote Play routing and all video/pacing policies are unchanged.

Test first without VPN on the Vita; verify sign-in, catalog, launch and a short session. Repeat with VPN only if necessary, and send redacted B452 boot/session logs. Look for b452_region_login, b452_region_probe, b452_region_selected and actual ICE RTT. No guarantee of access or compatibility; region restrictions and service terms still apply. Do not include credentials in shared logs.

Credits: Day-OS, Better xCloud/redphx and upstream contributors, and the testers who reported regional errors.
