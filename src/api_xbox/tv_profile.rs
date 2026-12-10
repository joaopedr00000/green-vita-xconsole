//! B454 tester: public Samsung browser user-agent profiles, not device attestation.
// The active profile is immutable for the process; a change requires restart.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Profile{Original,Tizen7Ua,Tizen7Metadata,Tizen9Metadata,SamsungTvClass}
impl Profile{
 pub(crate) fn parse(s:&str)->Self{match s.trim(){"original"=>Self::Original,"tizen7-ua"=>Self::Tizen7Ua,"tizen7"=>Self::Tizen7Metadata,"tizen9"=>Self::Tizen9Metadata,"samsungtv"=>Self::SamsungTvClass,_=>Self::Tizen7Metadata}}
 pub(crate) fn label(self)->&'static str{match self{Self::Original=>"REGIONAL_ONLY",Self::Tizen7Ua=>"TIZEN7_UA_ONLY",Self::Tizen7Metadata=>"TIZEN7_METADATA",Self::Tizen9Metadata=>"TIZEN9_METADATA",Self::SamsungTvClass=>"SAMSUNGTV_CLIENT_EXPERIMENT"}}
 pub(crate) fn client_header(self)->&'static str{if self==Self::SamsungTvClass{"SAMSUNGTV"}else{"XboxComBrowser"}}
 pub(crate) fn active(self)->bool{self!=Self::Original}
 pub(crate) fn metadata(self)->bool{matches!(self,Self::Tizen7Metadata|Self::Tizen9Metadata|Self::SamsungTvClass)}
 pub(crate) fn ua(self)->Option<&'static str>{match self{Self::Original=>None,Self::Tizen7Ua|Self::Tizen7Metadata|Self::SamsungTvClass=>Some("Mozilla/5.0 (SMART-TV; Linux; Tizen 7.0) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/6.0 Chrome/94.0.4606.31 TV Safari/537.36"),Self::Tizen9Metadata=>Some("Mozilla/5.0 (SMART-TV; Linux; Tizen 9.0) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/8.0 Chrome/120.0.6099.5 TV Safari/537.36")}}
 // Hypotheses for the public web SDK schema; NOT observed native Xbox TV app metadata.
 pub(crate) fn tv_fields(self)->Option<(&'static str,&'static str,&'static str)>{match self{Self::Tizen7Metadata|Self::SamsungTvClass=>Some(("7.0","QN90C","94.0.4606.31")),Self::Tizen9Metadata=>Some(("9.0","QN90F","120.0.6099.5")),_=>None}}
}
pub(crate) fn selected()->Profile{
 static VALUE:std::sync::OnceLock<Profile>=std::sync::OnceLock::new();
 *VALUE.get_or_init(||{
  if option_env!("GREEN_VITA_BUILD")!=Some("455"){return Profile::Original;}
  match std::fs::read("ux0:data/green-vita/b453-tv-profile.txt"){
   Ok(bytes) if bytes.len()<=64=>std::str::from_utf8(&bytes).map(Profile::parse).unwrap_or(Profile::Original),
   Ok(_)=>Profile::Original,
   Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Profile::SamsungTvClass,
   Err(_)=>Profile::Original,
  }
 })
}
pub(crate) fn cloud_offering(s:&str)->bool{matches!(s,"xgpuweb"|"xgpuwebf2p")}
pub(crate) fn gta_slug(s:&str)->bool{s.eq_ignore_ascii_case("GRANDTHEFTAUTOVI")||s.eq_ignore_ascii_case("GTAVI")}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn profiles(){for (s,p) in [("original",Profile::Original),("tizen7-ua",Profile::Tizen7Ua),("tizen7",Profile::Tizen7Metadata),("tizen9",Profile::Tizen9Metadata),("samsungtv",Profile::SamsungTvClass)]{assert_eq!(Profile::parse(s),p);}assert!(Profile::Tizen7Metadata.ua().unwrap().contains("Tizen 7.0"));assert!(Profile::Tizen9Metadata.ua().unwrap().contains("Tizen 9.0"));assert!(!Profile::Tizen7Ua.metadata());assert_eq!(Profile::Original.ua(),None);}
 #[test]fn offering_boundary(){assert!(cloud_offering("xgpuweb"));assert!(cloud_offering("xgpuwebf2p"));assert!(!cloud_offering("xhome"));assert!(!cloud_offering("xgpuconsole"));assert!(gta_slug("GrandTheftAutoVI"));assert!(!gta_slug("GrandTheftAutoV"));}
}

#[cfg(test)]mod b455_tests{use super::*;#[test]fn isolated_client_header(){let p=Profile::SamsungTvClass;assert_eq!(p.client_header(),"SAMSUNGTV");assert_eq!(p.ua(),Profile::Tizen7Metadata.ua());assert_eq!(p.tv_fields(),Profile::Tizen7Metadata.tv_fields());for q in [Profile::Original,Profile::Tizen7Ua,Profile::Tizen7Metadata,Profile::Tizen9Metadata]{assert_eq!(q.client_header(),"XboxComBrowser");}}}

// Decode only the bounded middle segment of a three-part readable JWT.
// No verification or claim mutation, no logging the token or payload.
// Encrypted/opaque credentials intentionally return None.
pub(crate) fn readable_payload(token:&str)->Option<Vec<u8>>{
 let mut parts=token.split('.');
 let header=parts.next()?;let body=parts.next()?;let signature=parts.next()?;
 if header.is_empty()||signature.is_empty()||parts.next().is_some()||body.is_empty()||body.len()>16384||body.len()%4==1{return None;}
 let mut bytes=Vec::with_capacity(body.len()*3/4);let mut acc=0u32;let mut bits=0u32;
 for c in body.bytes(){let v=match c{b'A'..=b'Z'=>c-b'A',b'a'..=b'z'=>c-b'a'+26,b'0'..=b'9'=>c-b'0'+52,b'-'=>62,b'_'=>63,_=>return None};acc=(acc<<6)|u32::from(v);bits+=6;if bits>=8{bits-=8;bytes.push((acc>>bits)as u8);acc&=(1u32<<bits)-1;}}
 if acc!=0{return None;}Some(bytes)
}
#[cfg(test)]mod payload_tests{use super::*;#[test]fn bounded_decode(){assert_eq!(readable_payload("a.e30.b"),Some(b"{}".to_vec()));assert!(readable_payload("a.b.c.d.e").is_none());assert!(readable_payload("a.!.b").is_none());assert!(readable_payload("a.e31.b").is_none());assert!(readable_payload("a.e30.").is_none());}}
