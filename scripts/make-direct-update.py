#!/usr/bin/env python3
"""Derive the direct-update package from the exact published VPK."""
import hashlib,json,pathlib,re,struct,sys,zipfile
vpk,tag,output=pathlib.Path(sys.argv[1]),sys.argv[2],pathlib.Path(sys.argv[3])
assert re.fullmatch(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-beta\.[1-9]\d*)?",tag)
files=["sce_sys/param.sfo","eboot.bin"]
limit=128*1024*1024
def entry(z,n):
    info=z.getinfo(n);assert 0<info.file_size<=limit
    h=hashlib.sha256()
    with z.open(info) as f:
        while b:=f.read(65536):h.update(b)
    return dict(name=n,size=info.file_size,sha256=h.hexdigest())
with zipfile.ZipFile(vpk) as z:
    assert z.testzip() is None
    names=[i.filename for i in z.infolist() if not i.is_dir()]
    assert len(names)==len(set(n.lower() for n in names))<=259
    for n in names:assert len(n)<=180 and all(re.fullmatch(r"[A-Za-z0-9._-]+",p) and p not in (".","..") for p in n.split("/"))
    assert set(files)<=set(names)
    assert not any(n.lower().endswith("legacy.self") for n in names)
    sfo=z.read(files[0]);assert len(sfo)<=8192 and sfo[:4]==b"\0PSF" and b"GREENVITA\0" in sfo
    m=dict(version=tag,files=[entry(z,n) for n in files],resources=[entry(z,n) for n in sorted(set(names)-set(files))])
    assert sum(x["size"] for x in m["files"]+m["resources"])<=limit
    assert all(x["size"]>100000 for x in m["files"][1:])
    h=json.dumps(m,separators=(",",":")).encode();assert 0<len(h)<=65536
    with output.open("wb") as f:
        f.write(b"GVUPD02\0"+struct.pack("<I",len(h))+h)
        for n in files:
            with z.open(n) as src:
                while b:=src.read(65536):f.write(b)
    assert output.stat().st_size<=limit
    print(tag,"direct update bytes",output.stat().st_size)
