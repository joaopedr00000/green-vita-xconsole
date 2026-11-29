#!/usr/bin/env python3
"""Use the actual Rust lab transforms and assert all decoded YUV hashes match."""
import pathlib,subprocess,sys
variants="BASE AUD F128 F256 F512 F1024 F2048 F4096 F8192 SPLIT2048 EXTRA512 START16_F2048 AUD_F2048 AUD_F8192 AUD_IP PREFIX4 AUD_IP_F2048 AUD_F1024 AUD_F4096 AUD_SPLIT2048 AUD_START16 AUD_PREFIX2048 AUD_ADAPTIVE".split()
for name in ["small","multi"]:
    pack=pathlib.Path("lab-fixtures")/(name+".aupack")
    hashes={}
    for mode in variants:
        raw=subprocess.check_output([sys.argv[1],str(pack),mode])
        hashes[mode]=subprocess.check_output(["ffmpeg","-v","error","-xerror","-f","h264","-i","pipe:0","-map","0:v:0","-pix_fmt","yuv420p","-f","hash","-hash","sha256","-"],input=raw).strip()
        assert hashes[mode]==hashes["BASE"],(name,mode,hashes[mode],hashes["BASE"])
    print(name, "all",len(variants),"variants software-decoded identically",hashes["BASE"].decode(),flush=True)
