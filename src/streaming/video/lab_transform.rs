//! Lossless Annex-B AU transformations. No SPS/PPS/slice rewriting.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Aud{Original,Insert,Remove,InsertIp}
impl Aud{pub fn label(self)->&'static str{match self{Self::Original=>"ORIGINAL",Self::Insert=>"INSERT_AUD",Self::Remove=>"REMOVE_AUD",Self::InsertIp=>"INSERT_AUD_IP"}}}
fn start(d:&[u8],from:usize)->Option<(usize,usize)>{
    for i in from..d.len(){if d[i..].starts_with(&[0,0,0,1]){return Some((i,i+4));}if d[i..].starts_with(&[0,0,1]){return Some((i,i+3));}}None
}
pub(crate) fn transform(source:&[u8],aud:Aud)->Result<Vec<u8>,&'static str>{
    if source.is_empty(){return Err("empty AU");}
    if aud==Aud::Original{return Ok(source.to_vec());}
    let Some((0,mut nal))=start(source,0)else{return Err("missing Annex B prefix");};
    let mut begin=0usize;let mut out=Vec::with_capacity(source.len()+6);
    // primary_pic_type=7 permits all slice types; rbsp_stop_one_bit follows.
    // Exactly one AUD before all other NAL units. Preserve every non-AUD byte.
    if aud==Aud::Insert||aud==Aud::InsertIp{out.extend_from_slice(&[0,0,0,1,9,if aud==Aud::InsertIp{0x30}else{0xf0}]);}
    loop{
        let next=start(source,nal);
        let end=next.map_or(source.len(),|x|x.0);
        if nal>=end{return Err("empty NAL");}
        let h=source[nal];if h&0x80!=0{return Err("forbidden NAL bit");}
        if h&31!=9{out.extend_from_slice(&source[begin..end]);}
        match next{Some((b,n))=>{begin=b;nal=n;},None=>break}
    }
    if out.is_empty(){return Err("AU without payload");}Ok(out)
}
pub(crate) fn pad(data:&mut Vec<u8>,padding:usize)->Result<u32,&'static str>{
    let n=data.len();
    if !matches!(padding,64|128|256)||n==0||n>u32::MAX as usize-padding{return Err("invalid padding or size");}
    data.try_reserve(padding).map_err(|_|"padding allocation")?;
    data.resize(n+padding,0);Ok(n as u32)
}
// Filler data NAL type 12 (nal_ref_idc=0). Legal suffix after VCL,
// FF bytes followed by RBSP stop bit. Never modify coded picture bytes.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Payload{Original,Minimum(usize),SplitMinimum(usize),Fixed(usize),StartupMinimum(usize),FourByte,PrefixMinimum(usize),Adaptive}
impl Payload{
    pub fn label(self)->String{match self{Self::Original=>"original".into(),Self::Minimum(n)=>format!("min{n}"),Self::SplitMinimum(n)=>format!("split_min{n}"),Self::Fixed(n)=>format!("extra{n}"),Self::StartupMinimum(n)=>format!("first16_min{n}"),Self::FourByte=>"four_byte_prefix".into(),Self::PrefixMinimum(n)=>format!("pre_vcl_min{n}"),Self::Adaptive=>"small4096_large2048".into()}}
}
fn filler(out:&mut Vec<u8>,total:usize)->Result<(),&'static str>{
    if !(6..=8192).contains(&total){return Err("filler size");}
    out.try_reserve(total).map_err(|_|"filler allocation")?;
    out.extend_from_slice(&[0,0,0,1,12]);
    out.resize(out.len()+total-6,0xff);out.push(0x80);Ok(())
}
fn normalize_prefixes(d:&[u8])->Result<Vec<u8>,&'static str>{
    let Some((0,mut n))=start(d,0)else{return Err("missing Annex B prefix");};
    let mut out=Vec::with_capacity(d.len()+32);
    loop{let next=start(d,n);let end=next.map_or(d.len(),|x|x.0);
        if n>=end||d[n]&0x80!=0{return Err("invalid NAL");}
        out.extend_from_slice(&[0,0,0,1]);out.extend_from_slice(&d[n..end]);
        match next{Some((_,p))=>n=p,None=>break}
    }Ok(out)
}
pub(crate) fn prepare(source:&[u8],aud:Aud,payload:Payload,index:usize)->Result<Vec<u8>,&'static str>{
    let mut out=transform(source,aud)?;
    match payload{
        Payload::Original=>{},
        Payload::FourByte=>out=normalize_prefixes(&out)?,
        Payload::Fixed(n)=>filler(&mut out,n)?,
        Payload::Adaptive=>{
            let n:usize=if source.len()<256{4096}else{2048};
            if out.len()<n{let extra=(n-out.len()).max(6);filler(&mut out,extra)?;}
        }
        Payload::PrefixMinimum(n)=>{
            // Filler before first VCL (after AUD/SPS/PPS/SEI). Validated in
            // software CI; device test is experimental and isolated.
            if !(128..=8192).contains(&n){return Err("minimum size");}
            if out.len()<n{
                let mut from=0;let mut offset=None;
                while let Some((b,p))=start(&out,from){
                    if out.get(p).is_some_and(|v|matches!(v&31,1|5)){offset=Some(b);break;}
                    from=p;
                }
                let b=offset.ok_or("no VCL for prefix filler")?;
                let mut nal=Vec::new();filler(&mut nal,(n-out.len()).max(6))?;
                out.splice(b..b,nal);
            }
        }
        Payload::Minimum(n)|Payload::SplitMinimum(n)|Payload::StartupMinimum(n)=>{
            if !(128..=8192).contains(&n){return Err("minimum size");}
            if matches!(payload,Payload::StartupMinimum(_))&&index>=16{return Ok(out);}
            let mut remaining=n.saturating_sub(out.len());
            if remaining>0{
                if matches!(payload,Payload::SplitMinimum(_)){
                    while remaining>128{filler(&mut out,128)?;remaining-=128;}
                }
                filler(&mut out,remaining.max(6))?;
            }
        }
    }
    Ok(out)
}
// Shared list used by the device harness and the host software verification.
pub(crate) const VARIANTS:[(&str,Aud,Payload);21]=[
    ("F128",Aud::Original,Payload::Minimum(128)),
    ("F256",Aud::Original,Payload::Minimum(256)),
    ("F512",Aud::Original,Payload::Minimum(512)),
    ("F1024",Aud::Original,Payload::Minimum(1024)),
    ("F2048",Aud::Original,Payload::Minimum(2048)),
    ("F4096",Aud::Original,Payload::Minimum(4096)),
    ("F8192",Aud::Original,Payload::Minimum(8192)),
    ("SPLIT2048",Aud::Original,Payload::SplitMinimum(2048)),
    ("EXTRA512",Aud::Original,Payload::Fixed(512)),
    ("START16_F2048",Aud::Original,Payload::StartupMinimum(2048)),
    ("AUD_F2048",Aud::Insert,Payload::Minimum(2048)),
    ("AUD_F8192",Aud::Insert,Payload::Minimum(8192)),
    ("AUD_IP",Aud::InsertIp,Payload::Original),
    ("PREFIX4",Aud::Original,Payload::FourByte),
    ("AUD_IP_F2048",Aud::InsertIp,Payload::Minimum(2048)),
    ("AUD_F1024",Aud::Insert,Payload::Minimum(1024)),
    ("AUD_F4096",Aud::Insert,Payload::Minimum(4096)),
    ("AUD_SPLIT2048",Aud::Insert,Payload::SplitMinimum(2048)),
    ("AUD_START16",Aud::Insert,Payload::StartupMinimum(2048)),
    ("AUD_PREFIX2048",Aud::Insert,Payload::PrefixMinimum(2048)),
    ("AUD_ADAPTIVE",Aud::Insert,Payload::Adaptive),
];
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn aud_round_trip(){
        let original=[0,0,0,1,0x67,0x42,0,0,1,0x68,0x80,0,0,0,1,0x65,0x88];
        let a=transform(&original,Aud::Insert).unwrap();
        assert_eq!(&a[..6],&[0,0,0,1,9,0xf0]);
        assert_eq!(&a[6..],&original);
        assert_eq!(transform(&a,Aud::Insert).unwrap(),a);
        assert_eq!(transform(&a,Aud::Remove).unwrap(),original);
        assert_eq!(transform(&original,Aud::Original).unwrap(),original);
    }
    #[test]fn padding_never_changes_es_size(){
        for p in [64,128,256]{let mut a=vec![1,2,3];assert_eq!(pad(&mut a,p),Ok(3));assert_eq!(&a[..3],&[1,2,3]);assert_eq!(a.len(),3+p);assert!(a[3..].iter().all(|&b|b==0));}
        assert!(pad(&mut vec![],64).is_err());assert!(pad(&mut vec![1],0).is_err());
    }
    #[test]fn filler_integrity(){
        let a=[0,0,0,1,0x61,0x80];
        for n in [128,256,512,1024,2048,4096,8192]{
            let b=prepare(&a,Aud::Original,Payload::Minimum(n),0).unwrap();
            assert_eq!(b.len(),n);assert_eq!(&b[..a.len()],&a);
            assert_eq!(&b[a.len()..a.len()+5],&[0,0,0,1,12]);
            assert!(b[a.len()+5..n-1].iter().all(|&x|x==0xff));assert_eq!(b[n-1],0x80);
        }
        let b=prepare(&a,Aud::Original,Payload::SplitMinimum(2048),0).unwrap();
        assert_eq!(b.len(),2048);
        assert_eq!(&b[..a.len()],&a);
        assert_eq!(prepare(&a,Aud::Original,Payload::StartupMinimum(2048),16).unwrap(),a);
        assert_eq!(prepare(&a,Aud::Original,Payload::Fixed(512),0).unwrap().len(),a.len()+512);
        assert_eq!(prepare(&a,Aud::InsertIp,Payload::Original,0).unwrap()[5],0x30);
        assert_eq!(prepare(&[0,0,1,0x61,0x80],Aud::Original,Payload::FourByte,0).unwrap(),a);
    }
    #[test]fn new_filler_variants(){
        let a=[0,0,0,1,0x61,0x80];
        let b=prepare(&a,Aud::Insert,Payload::PrefixMinimum(2048),0).unwrap();
        assert_eq!(b.len(),2048);assert_eq!(&b[..6],&[0,0,0,1,9,0xf0]);assert_eq!(&b[6..11],&[0,0,0,1,12]);assert_eq!(&b[b.len()-a.len()..],&a);
        assert_eq!(prepare(&a,Aud::Insert,Payload::Adaptive,0).unwrap().len(),4096);
    }
    #[test]fn malformed(){assert!(transform(&[],Aud::Insert).is_err());assert!(transform(&[0,0,1],Aud::Remove).is_err());assert!(transform(&[0,0,1,0x80],Aud::Insert).is_err());}
}

/** Terminal non-VCL NAL. Only lab synthetic sequences use this; no VCL rewrite. */
pub(crate) fn append_end_marker(source:&[u8],kind:u8)->Result<Vec<u8>,&'static str>{
    if !matches!(kind,10|11)||source.is_empty(){return Err("invalid terminal NAL");}
    let mut out=source.to_vec();
    // H.264 end_of_seq/end_of_stream RBSP syntax is empty.
    out.extend_from_slice(&[0,0,0,1,kind]);
    Ok(out)
}
#[cfg(test)]#[test]fn terminal_nal_preserves_source(){let a=[0,0,1,0x65,0x80];for k in [10,11]{let b=append_end_marker(&a,k).unwrap();assert_eq!(&b[..a.len()],&a);assert_eq!(&b[a.len()..],&[0,0,0,1,k]);}assert!(append_end_marker(&a,12).is_err());}
