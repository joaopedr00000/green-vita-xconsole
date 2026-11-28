//! Local B356 capture parser. No export, no network, no media in repository.
use super::lab_fixture::Fixture;
use h264_reader::nal::{Nal,RefNal,sps::SeqParameterSet};
use std::{fs::File,io::Read};
pub(super) const PATH:&str="ux0:data/xcloud-rust/avc-captures/capture-b356-1795883792-4.bin";
const LIMIT:usize=4*1024*1024+4096+1024;
pub(super) fn load()->anyhow::Result<Vec<u8>>{
    let f=File::open(PATH)?;
    let mut b=Vec::new();f.take((LIMIT+1) as u64).read_to_end(&mut b)?;
    anyhow::ensure!(b.len()<=LIMIT,"capture exceeds bound");Ok(b)
}
pub(super) struct Capture<'a>{pub fixture:Fixture<'a>,pub gaps:Vec<u64>,pub pts:Vec<u64>}
fn u32_at(d:&[u8],p:usize)->anyhow::Result<u32>{Ok(u32::from_le_bytes(d.get(p..p+4).ok_or_else(||anyhow::anyhow!("truncated capture"))?.try_into()?))}
fn u64_at(d:&[u8],p:usize)->anyhow::Result<u64>{Ok(u64::from_le_bytes(d.get(p..p+8).ok_or_else(||anyhow::anyhow!("truncated capture"))?.try_into()?))}
pub(super) fn start_code(d:&[u8],from:usize)->Option<(usize,usize)>{
    for i in from..d.len(){if d[i..].starts_with(&[0,0,0,1]){return Some((i,i+4));}if d[i..].starts_with(&[0,0,1]){return Some((i,i+3));}}None
}
pub(super) fn has_idr(d:&[u8])->bool{let mut p=0;while let Some((_,n))=start_code(d,p){if d.get(n).is_some_and(|b|b&31==5){return true;}p=n;}false}
fn validate(d:&[u8],first:bool)->anyhow::Result<()>{
    let Some((0,mut p))=start_code(d,0) else{anyhow::bail!("capture AU missing Annex B start code")};
    let(mut sps,mut pps,mut vcl,mut idr)=(false,false,0,false);
    loop{
        let next=start_code(d,p);
        let end=next.map_or(d.len(),|n|n.0);
        let mut e=end;while e>p&&d[e-1]==0{e-=1;}
        let n=&d[p..e];let h=*n.first().ok_or_else(||anyhow::anyhow!("empty capture NAL"))?;
        anyhow::ensure!(h&0x80==0,"forbidden NAL bit");
        match h&31{
            7=>{anyhow::ensure!(n.len()<=4096,"oversize SPS");let s=SeqParameterSet::from_bits(RefNal::new(n,&[],true).rbsp_bits()).map_err(|e|anyhow::anyhow!("SPS parse: {e:?}"))?;let dim=s.pixel_dimensions().map_err(|e|anyhow::anyhow!("SPS dimensions: {e:?}"))?;anyhow::ensure!(dim==(1280,720)&&s.max_num_ref_frames==1,"capture SPS mismatch");sps=true;}
            8=>pps=true,
            1=>vcl+=1,
            5=>{vcl+=1;idr=true;}
            6|9|12=>{},
            _=>anyhow::bail!("unsupported capture NAL type"),
        }
        match next{Some((_,n))=>p=n,None=>break}
    }
    anyhow::ensure!(vcl==1&&(!first||(idr&&sps&&pps)),"capture must start clean and contain one slice/AU");Ok(())
}
pub(super) fn parse(d:&[u8])->anyhow::Result<Capture<'_>>{
    anyhow::ensure!(d.len()<=LIMIT&&d.get(..8)==Some(b"GVAVCAP1".as_slice()),"capture header");
    let n=u32_at(d,8)? as usize;anyhow::ensure!(n==120,"capture must contain 120 AUs");
    let mut pos=12;let mut aus=Vec::with_capacity(n);let mut gaps=Vec::with_capacity(n);let mut pts=Vec::with_capacity(n);
    for i in 0..n{
        let len=u32_at(d,pos)? as usize;let stamp=u64_at(d,pos+8)?;let gap=u64_at(d,pos+16)?;
        anyhow::ensure!(len>0&&len<=2*1024*1024&&(i==0&&gap==0||i>0&&(1_000..=100_000).contains(&gap)),"capture AU length or gap");
        anyhow::ensure!(stamp>0&&pts.last().is_none_or(|&v|stamp>v&&stamp-v<=9000),"capture PTS");
        pos+=40;let end=pos.checked_add(len).ok_or_else(||anyhow::anyhow!("capture overflow"))?;
        let au=d.get(pos..end).ok_or_else(||anyhow::anyhow!("truncated AU"))?;validate(au,i==0)?;
        aus.push(au);gaps.push(gap);pts.push(stamp);pos=end;
    }
    anyhow::ensure!(pos==d.len(),"capture trailing bytes");Ok(Capture{fixture:Fixture{w:1280,h:720,aus},gaps,pts})
}
