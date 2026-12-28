<p align="center">
  <img src="assets/greenvita.svg" alt="GreenVita" width="220">
</p>

<h1 align="center">GreenVita</h1>

<p align="center">
  Xbox Cloud Gaming on PlayStation Vita.
  <br>
  A native Rust client with an egui/SDL2 interface and hardware H.264 decoding.
</p>

<p align="center">
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024-f74c00?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="PS Vita homebrew" src="https://img.shields.io/badge/PS%20Vita-homebrew-44aa00?style=for-the-badge">
  <img alt="Xbox Cloud Gaming" src="https://img.shields.io/badge/Xbox-Cloud%20Gaming-107c10?style=for-the-badge&logo=xbox&logoColor=white">
</p>


> [!NOTE]
> Local console streaming has not been tested because I do not have a modern
> Xbox console available for validation.

## GreenVita 0.3.10

[Download the latest release](https://github.com/joaopedr00000/green-vita-xconsole/releases/tag/v0.3.10) · [Release source](https://github.com/joaopedr00000/green-vita-xconsole/tree/v0.3.10) · [Release notes](https://github.com/joaopedr00000/green-vita-xconsole/blob/v0.3.10/docs/releases/v0.3.10-final-b472.md)

- Xbox Cloud Gaming with an experimental Xbox One offering and the original web offering as fallback. Remote Play / xHome support is present, but requires additional real-console validation.
- 720p stream input and 960×544 Vita output. H.264 uses the internal Mode80 decoder; NV12 is the default. **RGBA8888 with Internal is experimental and has not yet been validated on a physical Vita**. If RGBA texture allocation fails, the app falls back to NV12; if decoding fails, select NV12 manually.
- Automatic adaptive 30/60 FPS cadence, Hybrid Pull recovery and native frame-ready wake, with the low-latency policies from RC5. This adapts to the source; it does not force a game to run at 60 FPS.
- Cloud-region compatibility: the original connection is tried first. Only an explicit `InvalidCountry` response can trigger an approximate country lookup and a nearby-region retry. This does not change the real IP or guarantee access, region selection, or lower latency. Regional fallback remains experimental and needs tests in unsupported countries.
- Simplified diagnostics and 60-second benchmarks are stored in `ux0:data/green-vita/diagnostics-sessions/`. Inactive session and boot archives older than 48 hours are removed at startup and checked periodically while the app is running. A correct Vita system clock is required; active files are preserved.
- Installation from the VPK and compatible in-app updates. See the release notes for known limitations.

### Performance reference

The supplied **B471 / RC5** physical-Vita logs recorded a weighted local video-pipeline mean of **16.29 ms at 30 FPS** (10 one-minute windows) and **16.95 ms at 60 FPS** (15 windows). These are reference results from RC5, not a new measurement of the final B472 package or full button-to-screen latency. Sessions were not controlled A/B tests; frame-time spikes and dropped frames were also observed. Performance depends on the game, server and connection.

## Install

You need a homebrew-enabled PS Vita with VitaShell and an Xbox account that has
access to Xbox Cloud Gaming.

1. Download `green-vita.vpk` from [GreenVita v0.3.10](https://github.com/joaopedr00000/green-vita-xconsole/releases/tag/v0.3.10). Keep a previous compatible VPK if you need to roll back. If migrating from an older dual-engine build, install the full VPK using VitaShell.
2. Transfer the VPK to the Vita.
3. Install it with VitaShell.
4. Launch GreenVita and complete the device-code sign-in.

> [!IMPORTANT]
> Enable **Unsafe Homebrew** in HENkaku Settings. GreenVita needs access to the
> Vita hardware video-decoder module.

## Experimental Xbox One connection

This fork keeps the original GreenVita interface, settings, controller support, xCloud and xHome features. When connecting to Xbox Cloud Gaming, it automatically tries the `xgpuconsole` offering with Xbox One client metadata and silently falls back to the original `xgpuweb`/`xgpuwebf2p` connection when the console attempt fails. The console attempt is **experimental** and does not provide genuine Xbox hardware authentication, guarantee game compatibility or bypass Microsoft's server-side access controls.

The original source project is [Day-OS/green-vita](https://github.com/Day-OS/green-vita). This fork includes the extra console-offering experiment and optional adaptive streaming profiles (6/10/15 Mbps requested RTCP REMB), video jitter diagnostics, adaptive audio buffering and manual session restart. Console-only games are not confirmed playable.

## Previous releases\n\nThe sections below describe historical versions and their behavior, not the current release.\n\n### 0.3.8 — Modern-only, adaptive 30 FPS decoder recovery

Build 386 retains the physical Vita-tested B385 streaming policy: latency-weighted AVCDEC pulls at 12–16 ms for confirmed 30 FPS, guarded 60 FPS pulls, 720p input and direct BGR565 output. Session archives and separate cadence-specific benchmarks are in `ux0:data/green-vita/diagnostics-sessions/`. The bundled Legacy executable and switch menu are removed; old data is preserved. The single-engine direct-update format is V2. One manual VPK installation is required to cross from earlier dual-engine builds. B385 reference local pipeline averages: 67.14 ms at 30 FPS and 46.48 ms at 60 FPS, not end-to-end latency. See [release notes](docs/releases/v0.3.8.md).

### 0.3.7 — Global AVCDEC Pull

Automatic hardware-decoder empty-unit pulls are enabled in every Modern streaming profile, with the original Beta 6 policy, frame identity checks and automatic fault protection. No user toggle. The 720p input, direct 544p BGR565 output, CDRAM-first allocation and Beta 5 cadence are unchanged. Beta 6 physical Vita feedback confirmed improved perceived responsiveness without visible quality loss; available logs show repeated recovery to two pending pictures. Offline B410 60 FPS long replay: 52.13 ms to 37.23 ms mean decoder arrival age. These are not full input-to-screen latency figures. The built-in updater and xHome control-profile corrections are included. Original Legacy engine remains available. See [full release notes](docs/releases/v0.3.7.md).

### 0.3.5 Final — Adaptive 30/60 FPS pacing

Native 720p AVCDEC output to three guarded BGR565 textures; GPU scales to the Vita screen. B4/B5 pacing and B6 cadence hysteresis, original RTP-derived PTS/DTS, one reference and PHYCONT_NC preferred. The beta capture, fixed-output CPU copy, regular-PTS option and startup trace are excluded. Physical Vita reference benchmarks: B4 150.16 ms at 30 FPS versus 319.51 ms in v0.3.4; B5 80.44 ms at 60 FPS versus 100.32 ms in v0.3.4. These are local pipeline measurements from prior betas, not fresh final-VPK benchmarks; four-frame retention remains. See [release notes](docs/releases/v0.3.5.md).

### 0.3.4 Final — Public decoder and verified frame timing

Based on the physical Vita-tested Build 18, with bounded diagnostic retention from Build 19, proactive decoder recreation disabled, and the installed-version update notification corrected. Single-picture Public H.264 decoding, three BGR565 textures, 64-byte zeroed input padding and returned-picture PTS correlation. The 60-second Build 18 benchmarks reported 90.14 ms and 102.53 ms mean local pipeline latency; not button-to-photon. The final package is rebuilt for the release corrections; these are reference measurements, not new measurements of the final VPK. See [release notes in English, Portuguese and Spanish](docs/releases/v0.3.4.md).

### 0.3.3 Final — Extreme latency update

**Front touch update:** the fourth per-game setting moves L3/R3 to the lower half of the front touchscreen, leaving the lower rear panel free. Upper rear mapping remains configurable. The original 0.3.3 package is preserved as a rollback asset in the same release. No version bump or streaming pipeline changes.

Universal Extreme synchronization, direct frame-ready presentation, automatic Gamepad RAW, adaptive audio refill and a six-page diagnostic HUD with a 60-second benchmark. Physical Vita final benchmark: 3,066 samples, 4.99 ms mean, 2.59 ms minimum, 7.65 ms P95 and 9.19 ms P99. These measure client pipeline time, not total button-to-screen latency. The tester reports excellent video quality, improved perceived responsiveness and uninterrupted audio in the final Flight Simulator session.

Read the complete [release notes in English, Portuguese and Spanish](docs/releases/v0.3.3.md) for the full changelog, benchmark methodology and limitations.

## Build

### 1. Install VitaSDK

GreenVita follows the official [VitaSDK/VDPM setup](https://github.com/vitasdk/vdpm).
On Arch Linux, install the host tools first:

```sh
sudo pacman -S --needed base-devel git cmake python wget patch p7zip tar pkgconf rustup
```

Then bootstrap VitaSDK and its port libraries:

```sh
git clone https://github.com/vitasdk/vdpm
cd vdpm
./bootstrap-vitasdk.sh

export VITASDK=/usr/local/vitasdk
export PATH="$VITASDK/bin:$PATH"

./install-all.sh
```

`install-all.sh` installs the Vita port libraries used by this project,
including SDL2 and Opus. The old vitaGL/vitaShaRK dependency list is not needed.

Add these exports to your shell profile so future terminals can find VitaSDK:

```sh
export VITASDK=/usr/local/vitasdk
export PATH="$VITASDK/bin:$PATH"
```

> [!TIP]
> On Windows, VitaSDK recommends following the Linux instructions through
> WSL2. MSYS2 is also supported by VDPM, but WSL2 is the simpler route.

### 2. Install the Rust tools

```sh
rustup toolchain install nightly
cargo +nightly install cargo-vita
```

See the official [`cargo-vita` documentation](https://github.com/vita-rust/cargo-vita)
for its complete command reference.

### 3. Build the VPK

The default `master` branch is older than this release. Check out the release tag to build the exact 0.3.10 source:

```sh
git clone https://github.com/joaopedr00000/green-vita-xconsole.git
cd green-vita-xconsole
git checkout v0.3.10
make vpk
```

The Makefile supplies the required Vita Rust flags. The resulting package is:

```text
target/armv7-sony-vita-newlibeabihf/release/green-vita.vpk
```

<details>
<summary>Building without Make</summary>

Unix-like shell:

```sh
RUSTFLAGS="-C target-feature=-neon" cargo +nightly vita build vpk --release
```

Windows PowerShell:

```powershell
$env:RUSTFLAGS = "-C target-feature=-neon"
cargo +nightly vita build vpk --release
```

The repository contains platform wrappers under [`tools/`](tools/) so Cargo can
find the Vita compiler, archiver, and pkg-config implementation on Unix and Windows.

</details>

## Develop On Hardware

For the commands below, install
[`vitacompanion`](https://github.com/devnoname120/vitacompanion) on the Vita and
leave its FTP server running.

### First installation

```sh
make upload-vpk VITA_IP=192.168.0.103
```

This uploads the package to `ux0:/data/green-vita.vpk`; it does not install it.
Open VitaShell and install that file once. To choose another upload directory:

```sh
make upload-vpk VITA_IP=192.168.0.103 VITA_UPLOAD_DIR=ux0:/downloads/
```

### Fast update and run

After the VPK is installed:

```sh
make update-run-vita VITA_IP=192.168.0.103
```

This rebuilds `eboot.bin`, replaces `ux0:/app/GREENVITA/eboot.bin`, and starts
the application. `make run-vita VITA_IP=...` is an alias for the same command.

> [!CAUTION]
> The update command replaces only `eboot.bin`. Reinstall the complete VPK
> whenever package metadata or files under `static/` change.

<details>
<summary>FTP error 550: File not found</summary>

The destination directory must already exist. Install the VPK before using
`update-run-vita`, and make sure the upload directory passed through
`VITA_UPLOAD_DIR` exists on the Vita memory card.

</details>
## Credits

- [Greenlight](https://github.com/unknownskl/greenlight), an open-source xCloud
  and Xbox home-streaming client that served as a protocol and UX reference
- [xbox-xcloud-player](https://github.com/unknownskl/xbox-xcloud-player), the
  WebRTC streaming library used by Greenlight and a key reference for xCloud
  and xHome session handling
- [Day-OS/green-vita](https://github.com/Day-OS/green-vita), the original GreenVita project
- [Vitaki](https://github.com/mauricio-gg/vitaki-vitarps5), prior art for AVCDEC empty-unit recovery ([PR #422](https://github.com/mauricio-gg/vitaki-vitarps5/pull/422)); independent Rust implementation in GreenVita
- [Vita Moonlight](https://github.com/xyzz/vita-moonlight), a major reference
  for low-latency streaming and hardware video decoding on the PS Vita
- PS Vita icon used in the GreenVita logo: "PS Vita" by Mark Davis from
  [The Noun Project](https://thenounproject.com/icon/ps-vita-203775/)
- [VitaSDK](https://vitasdk.org/) and the
  [vita-rust](https://github.com/vita-rust) ecosystem

GreenVita is an independent homebrew project and is not affiliated with or
endorsed by Microsoft, Xbox, Sony, or PlayStation.

## License

GreenVita is licensed under the [Mozilla Public License 2.0](LICENSE).

## 0.3.2 Final

Global Gamepad RAW, adaptive presentation queue recovery, direct decoded texture handoff, optimized diagnostic HUD, ICE RTT telemetry and AES-256-GCM credential vault. Six final physical Vita samples measured 40.70–60.29 ms local pipeline latency (50.05 ms arithmetic mean), at 57–58 presented FPS. These are short snapshots, not total input-to-screen latency. The tested VPK is from Actions run #45765033213. See [bilingual release notes](docs/releases/v0.3.2.md) for details and limitations.
