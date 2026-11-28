#!/usr/bin/env python3
"""Generate deterministic, non-copyrighted 120-AU Annex B test fixtures."""
import hashlib, json, pathlib, re, struct, subprocess
out=pathlib.Path("lab-fixtures")
out.mkdir(exist_ok=True)
for w,h in [(1280,720),(960,544)]:
    raw=out/f"{w}x{h}.h264"
    subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-f","lavfi","-i",f"testsrc2=size={w}x{h}:rate=60","-frames:v","120","-an","-c:v","libx264","-pix_fmt","yuv420p","-profile:v","main","-level:v","3.2","-preset","veryfast","-tune","zerolatency","-threads","1","-crf","23","-x264-params","aud=1:repeat-headers=1:ref=1:bframes=0:keyint=120:min-keyint=120:scenecut=0:slices=1","-f","h264",str(raw)],check=True)
    meta=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-show_frames","-select_streams","v:0","-of","json",str(raw)]))
    stream=meta["streams"][0]
    frames=meta["frames"]
    assert (stream["width"],stream["height"],stream["level"])==(w,h,32),stream
    assert stream["profile"]=="Main" and stream["has_b_frames"]==0,stream
    assert len(frames)==120 and frames[0]["key_frame"]==1 and frames[0]["pict_type"]=="I"
    assert all(x["pict_type"]=="P" and x["key_frame"]==0 for x in frames[1:])
    data=raw.read_bytes()
    offsets=[m.start() for m in re.finditer(rb"\x00\x00(?:\x00)?\x01\x09",data)]
    assert len(offsets)==120 and offsets[0]==0,(len(offsets),offsets[:1])
    offsets.append(len(data))
    aus=[data[a:b] for a,b in zip(offsets,offsets[1:])]
    def nal_types(au):
        return [au[m.end()]&31 for m in re.finditer(rb"\x00\x00(?:\x00)?\x01",au) if m.end()<len(au)]
    assert {5,7,8}.issubset(nal_types(aus[0]))
    assert all(1 in nal_types(a) and 5 not in nal_types(a) for a in aus[1:])
    pack=b"GVAVC01\0"+struct.pack("<III",w,h,len(aus))+b"".join(struct.pack("<I",len(a))+a for a in aus)
    (out/f"{w}x{h}.aupack").write_bytes(pack)
    print(f"{w}x{h} {len(aus)} AUs {len(pack)} bytes sha256={hashlib.sha256(pack).hexdigest()}",flush=True)
    raw.unlink()
