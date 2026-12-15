#!/usr/bin/env python3
"""Apply instrumentation to precisely v0.5.46. Abort if source anchors drift."""
from pathlib import Path
import sys
root=Path(sys.argv[1])
base=root/"src/streaming/video"
def once(s,a,b):
    if s.count(a)!=1: raise SystemExit(f"Expected exactly one anchor: {a[:90]!r}; got {s.count(a)}")
    return s.replace(a,b,1)
mod=base/"mod.rs"
mod.write_text(once(mod.read_text(),"mod decoder;","mod decoder;\npub(crate) mod comparison;"))
(base/"comparison.rs").write_bytes(Path(__file__).with_name("upstream_benchmark.rs").read_bytes())
p=base/"worker.rs"
s=p.read_text()
s=once(s,"    let mut decoder = Some(initial_decoder);","    let mut decoder = Some(initial_decoder);\n    let mut comparison = super::comparison::Comparison::new();")
s=once(s,"                    decoder = None;\n                    continue;","                    decoder = None;\n                    comparison.reset();\n                    continue;")
s=once(s,"                let loop_started_at = Instant::now();","                let loop_started_at = Instant::now();\n                comparison.au(loop_started_at, crate::shell::direct_present::DECODER_PRESENTS.load(Ordering::Relaxed), drain::LOW_DELAY_ACTIVE.load(Ordering::Relaxed));")
s=once(s,"                        drain_method,\n                    );","                        drain_method,\n                        &mut comparison,\n                    );")
s=once(s,"                    drain_method,\n                );","                    drain_method,\n                    &mut comparison,\n                );")
s=once(s,"    }\n}\n\nfn decode_queued_access_unit(","    }\n    comparison.finish();\n}\n\nfn decode_queued_access_unit(")
s=once(s,"    drain_method: u8,\n) -> DecodeReport {","    drain_method: u8,\n    comparison: &mut super::comparison::Comparison,\n) -> DecodeReport {")
s=once(s,"                decode_result = decode_caught(decoder, &access_unit.data, direct_target.target);","                if let Some(d) = decoder.as_mut() { d.set_next_origin(access_unit.queued_at); }\n                decode_result = decode_caught(decoder, &access_unit.data, direct_target.target);")
s=once(s,"                crate::shell::direct_present::present_target(\n","                let comparison_origin = decoder.as_ref().and_then(|d| d.last_output_origin());\n                let comparison_before = Instant::now();\n                let comparison_ok = crate::shell::direct_present::present_target(\n")
s=once(s,"                let (texture_index, generation) = direct_target.mark_presented();","                let comparison_after = Instant::now();\n                comparison.present(comparison_after, comparison_before, comparison_origin, comparison_ok, decode_call_us);\n                let (texture_index, generation) = direct_target.mark_presented();")
p.write_text(s)
main=root/"src/main.rs"
main.write_text(once(main.read_text(),"fn main() -> anyhow::Result<()> {","fn main() -> anyhow::Result<()> {\n    crate::streaming::video::comparison::boot_marker();"))
cargo=root/"Cargo.toml"
c=once(cargo.read_text(),'title_id = "GREENVITA"','title_id = "GVCOMP546"')
c=once(c,'title_name = "GreenVita"','title_name = "GreenVita Compare 0.5.46"')
cargo.write_text(c)
print("Patched upstream worker: direct present return, PTS origin, per-frame samples, failed presents, original behavior preserved.")
