#!/usr/bin/env python3
"""Generate and validate independent, synthetic H.264 startup fixtures."""
import hashlib, json, pathlib, re, struct, subprocess
out=pathlib.Path("lab-fixtures")
out.mkdir(exist_ok=True)
for name,idrs,w,h,refs,fps in [
    ("single",[0],1280,720,1,60),("vui30",[0],1280,720,1,30),("network60",[0,30,60,90],1280,720,1,60),("network30",[0,30,60,90],1280,720,1,30)]:
    raw=out/f"{name}.h264"
    # A mostly static scene gives small P slices without removing references.
    source=f"color=c=gray:size={w}x{h}:rate={fps}" if name.startswith("small") else f"testsrc2=size={w}x{h}:rate={fps}"
    params=f"aud=1:repeat-headers=1:ref={refs}:bframes=0:keyint=120:min-keyint=1:scenecut=0:slices=1"
    if name=="small_weighted_off":params+=":weightp=0"
    subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-f","lavfi","-i",source,"-frames:v","120","-an","-c:v","libx264","-pix_fmt","yuv420p","-profile:v","main","-level:v","3.2","-preset","veryfast","-tune","zerolatency","-threads","1","-crf","23","-forced-idr","1","-force_key_frames","expr:"+"+".join(f"eq(n,{i})" for i in idrs),"-x264-params",params,"-f","h264",str(raw)],check=True)
    meta=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-show_frames","-select_streams","v:0","-of","json",str(raw)]))
    stream=meta["streams"][0]
    frames=meta["frames"]
    assert (stream["width"],stream["height"],stream["level"])==(w,h,32),stream
    assert stream["profile"]=="Main" and stream["has_b_frames"]==0,stream
    assert len(frames)==120
    assert [i for i,x in enumerate(frames) if x["key_frame"]]==idrs
    assert all(x["pict_type"]==("I" if i in idrs else "P") for i,x in enumerate(frames))
    data=raw.read_bytes()
    offsets=[m.start() for m in re.finditer(rb"\x00\x00(?:\x00)?\x01\x09",data)]
    assert len(offsets)==120 and offsets[0]==0,(len(offsets),offsets[:1])
    offsets.append(len(data))
    aus=[data[a:b] for a,b in zip(offsets,offsets[1:])]
    def nal_types(au):
        return [au[m.end()]&31 for m in re.finditer(rb"\x00\x00(?:\x00)?\x01",au) if m.end()<len(au)]
    assert [i for i,a in enumerate(aus) if 5 in nal_types(a)]==idrs
    for i,a in enumerate(aus):
        types=nal_types(a)
        assert ({5,7,8}.issubset(types) and 1 not in types) if i in idrs else (1 in types and 5 not in types)
    # Decode all pictures in software to reject corrupt or invalid reference chains.
    subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-xerror","-i",str(raw),"-f","null","-"],check=True)
    # Record actual SPS fields (rather than claiming exact host equivalence).
    trace=subprocess.check_output(["ffmpeg","-hide_banner","-loglevel","info","-i",str(raw),"-c:v","copy","-bsf:v","trace_headers","-frames:v","1","-f","null","-"],stderr=subprocess.STDOUT).decode()
    fields=["profile_idc","level_idc","pic_order_cnt_type","max_num_ref_frames","max_num_reorder_frames","max_dec_frame_buffering"]
    info={}
    for key in fields:
        m=re.search(r"\b"+key+r"\s+[01]+\s*=\s*(\d+)",trace)
        if m:info[key]=int(m.group(1))
    assert info.get("max_num_ref_frames")==refs and info.get("pic_order_cnt_type")==2,info
    assert info.get("max_num_reorder_frames")==0 and info.get("max_dec_frame_buffering")==refs,info
    pack=b"GVAVC01\0"+struct.pack("<III",w,h,len(aus))+b"".join(struct.pack("<I",len(a))+a for a in aus)
    (out/f"{name}.aupack").write_bytes(pack)
    print(f"{name} IDR AUs={[i+1 for i in idrs]} SPS={info} bytes={len(pack)} sha256={hashlib.sha256(pack).hexdigest()}",flush=True)
    # Software reference: verify AUD insertion/removal changes no decoded pixels.
    def decoded_hash(path):
        return subprocess.check_output(["ffmpeg","-hide_banner","-loglevel","error","-xerror","-i",str(path),"-map","0:v:0","-pix_fmt","yuv420p","-f","hash","-hash","sha256","-"])
    expected=decoded_hash(raw)
    for mode in ["insert","remove"]:
        altered=out/f"{name}-{mode}.h264"
        changed=[]
        for au in aus:
            starts=list(re.finditer(rb"\x00\x00(?:\x00)?\x01",au))
            parts=[au[m.start():starts[i+1].start() if i+1<len(starts) else len(au)] for i,m in enumerate(starts) if au[m.end()]&31!=9]
            changed.append((b"\x00\x00\x00\x01\x09\xf0" if mode=="insert" else b"")+b"".join(parts))
        altered.write_bytes(b"".join(changed))
        assert decoded_hash(altered)==expected,(name,mode,"software decoded pixels changed")
        altered.unlink()
    print(f"{name} software_yuv_sha256={expected.decode().strip()} small_au_count={sum(len(a)<100 for a in aus)}",flush=True)
    # Verify legal terminal sequence/stream markers and clean IDR restart in software.
    for kind in (10,11):
        terminal=out/f"{name}-end{kind}.h264"
        terminal.write_bytes(data+b"\x00\x00\x00\x01"+bytes([kind]))
        assert decoded_hash(terminal)==expected,(name,kind,"terminal NAL changed decoded pixels")
        terminal.unlink()
    raw.unlink()

# Real generated 48k stereo Opus audio (20ms frames); no personal media.
ogg=out/"lab-audio.ogg"
subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-f","lavfi","-i","sine=frequency=440:sample_rate=48000:duration=4","-ac","2","-c:a","libopus","-b:a","96k","-frame_duration","20",str(ogg)],check=True)
data=ogg.read_bytes()
pos=0
partial=bytearray()
packets=[]
while pos<len(data):
    assert data[pos:pos+4]==b"OggS"
    n=data[pos+26]
    sizes=data[pos+27:pos+27+n]
    pos+=27+n
    for size in sizes:
        partial.extend(data[pos:pos+size])
        pos+=size
        if size<255:
            packets.append(bytes(partial))
            partial.clear()
assert not partial and packets[0].startswith(b"OpusHead") and packets[1].startswith(b"OpusTags")
packets=packets[2:]
assert 190<=len(packets)<=205 and all(0<len(p)<=1275 for p in packets)
(out/"audio.aupack").write_bytes(b"GVOPUS1\0"+struct.pack("<I",len(packets))+b"".join(struct.pack("<I",len(p))+p for p in packets))
ogg.unlink()

# B420: controlled YUV charts with explicit matrix and range.
# Top half: six flat patches; bottom half: a smooth luma ramp.
for name, matrix, full in [("chart601","smpte170m",False),("chart709","bt709",False),("chartfull","bt709",True)]:
    w,h=1280,720
    lo,hi=(0,255) if full else (16,235)
    patches=[(lo,128,128),(hi,128,128),(81,90,240),(145,54,34),(41,240,110),(128,128,128)]
    y=bytes(patches[min(5,x*6//w)][0] if j<h//2 else lo+(hi-lo)*x//(w-1) for j in range(h) for x in range(w))
    u=bytes(patches[min(5,x*6//(w//2))][1] if j<h//4 else 128 for j in range(h//2) for x in range(w//2))
    v=bytes(patches[min(5,x*6//(w//2))][2] if j<h//4 else 128 for j in range(h//2) for x in range(w//2))
    src=out/f"{name}.yuv";src.write_bytes(y+u+v);raw=out/f"{name}.h264"
    subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-stream_loop","-1","-f","rawvideo","-pixel_format","yuv420p","-video_size",f"{w}x{h}","-framerate","60","-i",str(src),"-frames:v","120","-an","-c:v","libx264","-profile:v","main","-level:v","3.2","-preset","veryfast","-tune","zerolatency","-threads","1","-qp","12","-colorspace",matrix,"-color_primaries",matrix,"-color_trc",matrix,"-color_range","pc" if full else "tv","-x264-params","aud=1:repeat-headers=1:ref=1:bframes=0:keyint=120:min-keyint=1:scenecut=0:slices=1","-f","h264",str(raw)],check=True)
    subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-xerror","-i",str(raw),"-f","null","-"],check=True)
    info=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(raw)]))["streams"][0]
    assert info["color_space"]==matrix and info["color_range"]==("pc" if full else "tv"),info
    data=raw.read_bytes();starts=[m.start() for m in re.finditer(rb"\x00\x00(?:\x00)?\x01\x09",data)]
    assert len(starts)==120 and starts[0]==0
    starts.append(len(data));aus=[data[a:b] for a,b in zip(starts,starts[1:])]
    (out/f"{name}.aupack").write_bytes(b"GVAVC01\0"+struct.pack("<III",w,h,len(aus))+b"".join(struct.pack("<I",len(a))+a for a in aus))
    print(name,info["color_space"],info["color_range"],flush=True)
    src.unlink();raw.unlink()
