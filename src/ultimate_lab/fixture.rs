//! Bounds-checked fixture parser shared by the offline hardware harness and host tests.
pub(crate) struct Fixture<'a>{pub w:u32,pub h:u32,pub aus:Vec<&'a [u8]>}
pub(crate) fn parse(data:&[u8])->Result<Fixture<'_>,&'static str>{
    if data.get(..8)!=Some(b"GVAVC01\0".as_slice()){return Err("fixture magic");}
    let mut pos=8usize;
    fn read_u32(data:&[u8],pos:&mut usize)->Result<u32,&'static str>{
        let end=pos.checked_add(4).ok_or("fixture overflow")?;
        let v=data.get(*pos..end).ok_or("fixture truncated")?;
        *pos=end;Ok(u32::from_le_bytes(v.try_into().map_err(|_|"fixture integer")?))
    }
    let w=read_u32(data,&mut pos)?;let h=read_u32(data,&mut pos)?;let n=read_u32(data,&mut pos)?;
    if !matches!((w,h),(1280,720)|(960,544))||n!=120{return Err("fixture metadata");}
    let mut aus=Vec::with_capacity(n as usize);
    for _ in 0..n{
        let len=read_u32(data,&mut pos)? as usize;
        if len==0||len>2*1024*1024{return Err("fixture AU length");}
        let end=pos.checked_add(len).ok_or("fixture overflow")?;
        aus.push(data.get(pos..end).ok_or("fixture AU truncated")?);pos=end;
    }
    if pos!=data.len(){return Err("fixture trailing data");}
    Ok(Fixture{w,h,aus})
}
#[cfg(test)]mod tests{use super::*;
#[test]fn rejects_invalid(){assert!(parse(b"").is_err());let mut d=b"GVAVC01\0".to_vec();for x in [1280u32,720,120]{d.extend(x.to_le_bytes());}assert!(parse(&d).is_err());for _ in 0..120{d.extend(1u32.to_le_bytes());d.push(9);}assert_eq!(parse(&d).unwrap().aus.len(),120);d.push(0);assert!(parse(&d).is_err());}
}
