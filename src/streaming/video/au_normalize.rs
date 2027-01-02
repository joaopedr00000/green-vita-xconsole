//! B406 lab's AUD + minimum 2048-byte filler, bounded for live use.
//! Preserve all coded picture bytes. Only compatible Annex-B AUs are changed.
pub(crate) const MIN_AU:usize=2048;
const MAX_AU:usize=2*1024*1024;
const AUD:[u8;6]=[0,0,0,1,9,0xf0];
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Normalized{Applied,Bypassed}
fn start(d:&[u8],from:usize)->Option<(usize,usize)>{
    // A nonzero third byte other than 1 rules out three consecutive
    // positions. Retain the four-byte prefix preference of the lab format.
    let mut i=from+2;
    while i<d.len(){
        match d[i] {
            0 => i+=1,
            1 if d[i-2]==0 && d[i-1]==0 => {
                let four=i>=from+3 && d[i-3]==0;
                return Some((i-2-usize::from(four),i+1));
            }
            _ => i+=3,
        }
    }
    None
}
pub(crate) fn normalize(au:&mut Vec<u8>)->Normalized{
    if au.is_empty()||au.len()>MAX_AU{return Normalized::Bypassed;}
    let Some((0,mut n))=start(au,0)else{return Normalized::Bypassed;};
    let mut begin=0;let mut vcl=false;let mut nals=0usize;
    let mut leading_aud=0;
    let mut extra_auds=Vec::new();
    loop{
        let next=start(au,n);let end=next.map_or(au.len(),|v|v.0);
        if n>=end||au[n]&0x80!=0{return Normalized::Bypassed;}
        let kind=au[n]&31;nals+=1;
        if nals>512{return Normalized::Bypassed;}
        // Typical Xbox Main/Baseline AVC, including multiple slices. Leave
        // partitioned, extension, end-of-stream and unknown NALs untouched.
        match kind{1|5=>vcl=true,6|7|8|9|12=>{},_=>return Normalized::Bypassed}
        if kind==9 {
            if begin==0 {leading_aud=end;} else {extra_auds.push(begin..end);}
        }
        match next{Some((b,p))=>{begin=b;n=p;},None=>break}
    }
    if !vcl{return Normalized::Bypassed;}
    // Validation must finish before changing any source bytes. The RTP
    // assembler leaves space for AUD, filler and the native decoder guard.
    let capacity=au.len().max(MIN_AU)+AUD.len()+64+6;
    if au.try_reserve(capacity-au.len()).is_err(){return Normalized::Bypassed;}
    let mut read=leading_aud;
    let mut write=leading_aud;
    for range in extra_auds {
        if read!=write {au.copy_within(read..range.start,write);}
        write+=range.start-read;
        read=range.end;
    }
    if read!=write {
        au.copy_within(read..,write);
        au.truncate(write+au.len()-read);
    }
    if leading_aud!=AUD.len() {
        let end=au.len();
        let size=end-leading_aud+AUD.len();
        if size>end {au.resize(size,0);}
        au.copy_within(leading_aud..end,AUD.len());
        au.truncate(size);
    }
    au[..AUD.len()].copy_from_slice(&AUD);
    if au.len()<MIN_AU{
        let n=(MIN_AU-au.len()).max(6);
        au.extend_from_slice(&[0,0,0,1,12]);
        au.resize(au.len()+n-6,0xff);au.push(0x80);
    }
    Normalized::Applied
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn exact_lab_bytes(){
        let original=vec![0,0,0,1,0x67,0x42,0,0,1,0x68,0x80,0,0,0,1,0x65,0x88];
        let mut a=original.clone();assert_eq!(normalize(&mut a),Normalized::Applied);
        assert_eq!(a.len(),MIN_AU);assert_eq!(&a[..6],&AUD);
        assert_eq!(&a[6..6+original.len()],&original);
        let p=6+original.len();assert_eq!(&a[p..p+5],&[0,0,0,1,12]);
        assert!(a[p+5..MIN_AU-1].iter().all(|&b|b==0xff));assert_eq!(a[MIN_AU-1],0x80);
        let once=a.clone();assert_eq!(normalize(&mut a),Normalized::Applied);assert_eq!(a,once);
    }
    #[test]fn large_and_existing_aud(){
        let mut a=vec![0,0,1,9,0x30,0,0,1,0x61];a.resize(3000,0xff);
        let original=a.clone();assert_eq!(normalize(&mut a),Normalized::Applied);
        assert_eq!(&a[..6],&AUD);assert_eq!(&a[6..],&original[5..]);
    }
    #[test]fn bypass_preserves_bytes(){
        for mut a in [vec![],vec![1,2,3],vec![0,0,1,0x67,0x80],vec![0,0,1,0x61,0x80,0,0,1,0x0a,0x80],vec![0,0,1,0x81,0x80],vec![0,0,1]]{
            let old=a.clone();assert_eq!(normalize(&mut a),Normalized::Bypassed);assert_eq!(a,old);
        }
    }
    #[test]fn min_edge_and_multiple_slices(){
        let mut a=vec![0,0,1,0x61,0x80,0,0,1,0x61];a.resize(MIN_AU-7,0xff);
        assert_eq!(normalize(&mut a),Normalized::Applied);assert_eq!(a.len(),MIN_AU+5);
    }
    #[test]fn embedded_auds_and_mixed_prefixes_reuse_storage(){
        let mut a=Vec::with_capacity(4096);
        a.extend_from_slice(&[0,0,0,1,9,0x30,0,0,1,0x67,1,2,3,0,0,1,9,0x30,
            0,0,0,1,0x65,0,0,3,1,0,0,0,1,9,0xf0,0,0,1,0x61,4]);
        let ptr=a.as_ptr();
        assert_eq!(normalize(&mut a),Normalized::Applied);
        assert_eq!(ptr,a.as_ptr());
        let expected=[0,0,1,0x67,1,2,3,0,0,0,1,0x65,0,0,3,1,0,0,1,0x61,4];
        assert_eq!(&a[..6],&AUD);
        assert_eq!(&a[6..6+expected.len()],&expected);
    }
    #[test]fn prefix_search_matches_bytewise_scan(){
        for mut code in 0..3usize.pow(8) {
            let mut b=[0;8];
            for v in &mut b {*v=(code%3) as u8;code/=3;}
            for from in 0..=b.len(){
                let expected=(from..b.len()).find_map(|i|{
                    if b[i..].starts_with(&[0,0,0,1]){Some((i,i+4))}
                    else if b[i..].starts_with(&[0,0,1]){Some((i,i+3))}
                    else{None}
                });
                assert_eq!(start(&b,from),expected);
            }
        }
    }
}
