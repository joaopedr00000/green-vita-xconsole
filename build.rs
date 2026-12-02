// SPDX-License-Identifier: MPL-2.0
// Low-delay stub build adapted from OpenCloudGaming/OpenNOW-vita.
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=GREEN_VITA_BUILD");
    if let Ok(id) = env::var("GREEN_VITA_BUILD") {
        assert!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()), "GREEN_VITA_BUILD must contain only ASCII digits");
        if env!("CARGO_PKG_VERSION") == "0.3.9-beta.3" {
            assert_eq!(id, "394", "GREEN_VITA_BUILD must match test build");
        } else if env!("CARGO_PKG_VERSION") == "0.3.8" {
            assert_eq!(id, "386", "GREEN_VITA_BUILD must match stable release");
        } else if env!("CARGO_PKG_VERSION") == "0.3.7" {
            assert_eq!(id, "378", "GREEN_VITA_BUILD must match stable release");
        } else if let Some(beta) = env!("CARGO_PKG_VERSION").strip_prefix("0.3.7-beta.") {
            let expected = format!("37{}", beta);
            assert_eq!(id, expected, "GREEN_VITA_BUILD must match release version");
        }
    }
    println!("cargo:rerun-if-changed=vita-stubs/SceVideodecLowDelayUser.S");
    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("vita") {
        return;
    }


    // sceAvcdecSetLowDelayModeNongameapp lives in SceVideodecLowDelayUser (NID 0x6354EEFF),
    // not the SceVideodecUser library the SDK stub imports from. Assemble a correct import
    // stub (as/ar only; the SDK's C compiler is broken on this host).
    let vitasdk = PathBuf::from(env::var("VITASDK").expect("VITASDK env var is not set"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let gap_script=manifest_dir.join("vita-stubs/sce_gap.ld");
    println!("cargo:rerun-if-changed=vita-stubs/sce_gap.ld");
    println!("cargo:rustc-link-arg=-Wl,-T,{}",gap_script.display());
    let stub_src = manifest_dir.join("vita-stubs/SceVideodecLowDelayUser.S");
    let obj = out_dir.join("SceVideodecLowDelayUser.o");
    let lib = out_dir.join("libSceVideodecLowDelay_stub.a");

    let status = Command::new(vitasdk.join("bin/arm-vita-eabi-as"))
        .arg("--defsym")
        .arg("GEN_WEAK_EXPORTS=0")
        .arg(&stub_src)
        .arg("-o")
        .arg(&obj)
        .status()
        .expect("failed to run arm-vita-eabi-as");
    assert!(status.success(), "arm-vita-eabi-as failed for low-delay stub");

    let status = Command::new(vitasdk.join("bin/arm-vita-eabi-ar"))
        .arg("crus")
        .arg(&lib)
        .arg(&obj)
        .status()
        .expect("failed to run arm-vita-eabi-ar");
    assert!(status.success(), "arm-vita-eabi-ar failed for low-delay stub");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=SceVideodecLowDelay_stub");
}
