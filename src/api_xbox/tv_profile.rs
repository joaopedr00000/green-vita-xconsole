//! B454 tester: public Samsung browser user-agent profiles, not device attestation.
// The active profile is immutable for the process; a change requires restart.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Profile{Original,Tizen7Ua,Tizen7Metadata,Tizen9Metadata}
impl Profile{
 pub(crate) fn parse(s:&str)->Self{match s.trim(){"original"=>Self::Original,"tizen7-ua"=>Self::Tizen7Ua,"tizen7"=>Self::Tizen7Metadata,"tizen9"=>Self::Tizen9Metadata,_=>Self::Tizen7Metadata}}
 pub(crate) fn label(self)->&'static str{match self{Self::Original=>"REGIONAL_ONLY",Self::Tizen7Ua=>"TIZEN7_UA_ONLY",Self::Tizen7Metadata=>"TIZEN7_METADATA",Self::Tizen9Metadata=>"TIZEN9_METADATA"}}
 pub(crate) fn active(self)->bool{self!=Self::Original}
 pub(crate) fn metadata(self)->bool{matches!(self,Self::Tizen7Metadata|Self::Tizen9Metadata)}
 pub(crate) fn ua(self)->Option<&'static str>{match self{Self::Original=>None,Self::Tizen7Ua|Self::Tizen7Metadata=>Some("Mozilla/5.0 (SMART-TV; Linux; Tizen 7.0) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/6.0 Chrome/94.0.4606.31 TV Safari/537.36"),Self::Tizen9Metadata=>Some("Mozilla/5.0 (SMART-TV; Linux; Tizen 9.0) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/8.0 Chrome/120.0.6099.5 TV Safari/537.36")}}
 // Hypotheses for the public web SDK schema; NOT observed native Xbox TV app metadata.
 pub(crate) fn tv_fields(self)->Option<(&'static str,&'static str,&'static str)>{match self{Self::Tizen7Metadata=>Some(("7.0","QN90C","94.0.4606.31")),Self::Tizen9Metadata=>Some(("9.0","QN90F","120.0.6099.5")),_=>None}}
}
pub(crate) fn selected()->Profile{
 static VALUE:std::sync::OnceLock<Profile>=std::sync::OnceLock::new();
 *VALUE.get_or_init(||{
  if option_env!("GREEN_VITA_BUILD")!=Some("454"){return Profile::Original;}
  match std::fs::read("ux0:data/green-vita/b453-tv-profile.txt"){
   Ok(bytes) if bytes.len()<=64=>std::str::from_utf8(&bytes).map(Profile::parse).unwrap_or(Profile::Original),
   Ok(_)=>Profile::Original,
   Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Profile::Tizen7Metadata,
   Err(_)=>Profile::Original,
  }
 })
}
pub(crate) fn cloud_offering(s:&str)->bool{matches!(s,"xgpuweb"|"xgpuwebf2p")}
pub(crate) fn gta_slug(s:&str)->bool{s.eq_ignore_ascii_case("GRANDTHEFTAUTOVI")||s.eq_ignore_ascii_case("GTAVI")}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn profiles(){for (s,p) in [("original",Profile::Original),("tizen7-ua",Profile::Tizen7Ua),("tizen7",Profile::Tizen7Metadata),("tizen9",Profile::Tizen9Metadata)]{assert_eq!(Profile::parse(s),p);}assert!(Profile::Tizen7Metadata.ua().unwrap().contains("Tizen 7.0"));assert!(Profile::Tizen9Metadata.ua().unwrap().contains("Tizen 9.0"));assert!(!Profile::Tizen7Ua.metadata());assert_eq!(Profile::Original.ua(),None);}
 #[test]fn offering_boundary(){assert!(cloud_offering("xgpuweb"));assert!(cloud_offering("xgpuwebf2p"));assert!(!cloud_offering("xhome"));assert!(!cloud_offering("xgpuconsole"));assert!(gta_slug("GrandTheftAutoVI"));assert!(!gta_slug("GrandTheftAutoV"));}
}
