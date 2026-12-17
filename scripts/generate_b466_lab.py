#!/usr/bin/env python3
"""Generate deterministic synthetic 720p H.264 fixtures, no game assets."""
import pathlib, re, struct, subprocess, tempfile
out=pathlib.Path("static/lab")
out.mkdir(parents=True,exist_ok=True)
for width,height,prefix,fps in [(1280,720,"",30),(1280,720,"",60),(960,544,"native-",30),(960,544,"native-",60)]:
    with tempfile.TemporaryDirectory() as td:
        raw=pathlib.Path(td)/"test.h264"
        subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-f","lavfi","-i",f"testsrc2=size={width}x{height}:rate={fps}","-t","4","-an","-c:v","libx264","-profile:v","main","-level:v","3.2","-pix_fmt","yuv420p","-preset","veryfast","-tune","zerolatency","-b:v","6000k","-maxrate","6000k","-bufsize","600k","-threads","1","-x264-params",f"keyint={fps}:min-keyint={fps}:scenecut=0:ref=1:bframes=0:aud=1:repeat-headers=1:force-cfr=1","-f","h264",str(raw)],check=True)
        data=raw.read_bytes()
        # Split only on Annex B start codes (emulation prevention protects payload).
        starts=list(re.finditer(rb"\x00\x00(?:\x00)?\x01",data))
        frames=[];current=bytearray();mask=0
        for i,m in enumerate(starts):
            end=starts[i+1].start() if i+1<len(starts) else len(data)
            nal=data[m.end():end]
            if not nal: continue
            typ=nal[0]&31
            if typ==9 and current:
                frames.append((bytes(current),mask));current.clear();mask=0
            current.extend(b"\0\0\0\1"+nal);mask|=1<<typ
        if current: frames.append((bytes(current),mask))
        assert len(frames)==fps*4,(fps,len(frames))
        for i,(au,mask) in enumerate(frames):
            assert 0<len(au)<=2*1024*1024
            assert mask&((1<<1)|(1<<5)),(i,mask)
            if i%fps==0: assert mask&0x1a0==0x1a0,(i,mask)
        dest=out/f"{prefix}{fps}.gvlab"
        dest.write_bytes(b"GVL1"+struct.pack("<II",fps,len(frames))+b"".join(struct.pack("<II",len(au),mask)+au for au,mask in frames))
        assert dest.stat().st_size<=12*1024*1024
        print(dest,dest.stat().st_size,"bytes",len(frames),"AUs")
