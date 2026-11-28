//! Lossless Annex-B AU transformations. No SPS/PPS/slice rewriting.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Aud{Original,Insert,Remove}
impl Aud{pub fn label(self)->&'static str{match self{Self::Original=>"ORIGINAL",Self::Insert=>"INSERT_AUD",Self::Remove=>"REMOVE_AUD"}}}
fn start(d:&[u8],from:usize)->Option<(usize,usize)>{
    for i in from..d.len(){if d[i..].starts_with(&[0,0,0,1]){return Some((i,i+4));}if d[i..].starts_with(&[0,0,1]){return Some((i,i+3));}}None
}
pub(super) fn transform(source:&[u8],aud:Aud)->Result<Vec<u8>,&'static str>{
    if source.is_empty(){return Err("empty AU");}
    if aud==Aud::Original{return Ok(source.to_vec());}
    let Some((0,mut nal))=start(source,0)else{return Err("missing Annex B prefix");};
    let mut begin=0usize;let mut out=Vec::with_capacity(source.len()+6);
    // primary_pic_type=7 permits all slice types; rbsp_stop_one_bit follows.
    // Exactly one AUD before all other NAL units. Preserve every non-AUD byte.
    if aud==Aud::Insert{out.extend_from_slice(&[0,0,0,1,9,0xf0]);}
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
pub(super) fn pad(data:&mut Vec<u8>,padding:usize)->Result<u32,&'static str>{
    let n=data.len();
    if !matches!(padding,64|128|256)||n==0||n>u32::MAX as usize-padding{return Err("invalid padding or size");}
    data.try_reserve(padding).map_err(|_|"padding allocation")?;
    data.resize(n+padding,0);Ok(n as u32)
}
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
    #[test]fn malformed(){assert!(transform(&[],Aud::Insert).is_err());assert!(transform(&[0,0,1],Aud::Remove).is_err());assert!(transform(&[0,0,1,0x80],Aud::Insert).is_err());}
}
