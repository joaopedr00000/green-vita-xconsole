//! Match the region label, never rewrite an endpoint or move tokens between offerings.
fn code(host:&str,suffix:&str)->Option<String>{
    let h=host.strip_prefix("https://")?.trim_end_matches('/').to_ascii_lowercase();
    let c=h.strip_suffix(suffix)?;
    if c.is_empty()||c.len()>16||!c.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'){return None;}
    Some(c.to_owned())
}
pub(crate) fn matching_home<'a>(cloud:&str,advertised:impl IntoIterator<Item=&'a str>)->Option<&'a str>{
    let c=code(cloud,".core.gssv-play-prod.xboxlive.com")?;
    let mut matches=advertised.into_iter().filter(|h|code(h,".core.gssv-play-prodxhome.xboxlive.com").as_deref()==Some(c.as_str()));
    let first=matches.next()?;
    // Ambiguous endpoints are not guessed.
    if matches.any(|h|h!=first){None}else{Some(first)}
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn same_region_own_offering(){
        let cloud="https://weu.core.gssv-play-prod.xboxlive.com";
        let home="https://weu.core.gssv-play-prodxhome.xboxlive.com";
        let uk="https://uks.core.gssv-play-prodxhome.xboxlive.com";
        assert_eq!(matching_home(cloud,[uk,home]),Some(home));
        assert_eq!(matching_home(cloud,[uk]),None);
        assert_eq!(matching_home(cloud,[cloud]),None);
        assert_eq!(matching_home(cloud,["https://weu.core.gssv-play-prodxhome.xboxlive.com.evil.test"]),None);
        assert_eq!(matching_home("https://weu.core.gssv-play-prod.xboxlive.com@evil.test",[home]),None);
    }
}


// B427: a generic HTTP 400 is NOT sufficient for a regional retry.
// Only a definitive gateway rejection of the host/region qualifies.
// Never interpret entitlement, account, timeout or capacity failures as routing errors.
pub(crate) fn cloud_region_mismatch(message:&str)->bool{
    let lower=message.to_ascii_lowercase();
    lower.starts_with("xcloud request failed with 400 ")
        && (lower.contains("unexpected host format or region") || lower.contains("unexpected host origin"))
        && !["offeringdoesnotcontainTitle","offeringaccessdenied","devicetypenotallowed"].iter().any(|s|lower.contains(&s.to_ascii_lowercase()))
}
fn cloud_origin(host:&str)->Option<String>{
    let c=code(host,".core.gssv-play-prod.xboxlive.com")?;
    Some(format!("https://{c}.core.gssv-play-prod.xboxlive.com"))
}
fn core_hint(message:&str)->String{
    let lower=message.to_ascii_lowercase();
    lower.split("core:").nth(1).unwrap_or("").trim_start()
        .chars().take_while(|c|c.is_ascii_alphanumeric()||*c=='_'||*c=='-').filter(|c|c.is_ascii_alphanumeric()).take(32).collect()
}
pub(crate) fn cloud_retry_hosts<'a>(
    current:&str, default:&str, advertised:impl IntoIterator<Item=(&'a str,&'a str)>, message:&str, limit:usize
)->Vec<String>{
    if limit==0 || !cloud_region_mismatch(message){return Vec::new();}
    let current=cloud_origin(current);
    let default=cloud_origin(default);
    let hint=core_hint(message);
    let mut scored=Vec::<(u8,String)>::new();
    for (name,host) in advertised{
        let Some(origin)=cloud_origin(host) else{continue;};
        if current.as_ref()==Some(&origin){continue;}
        let name:String=name.to_ascii_lowercase().chars().filter(|c|c.is_ascii_alphanumeric()).collect();
        let matches=!hint.is_empty()&&(name.contains(&hint)||(hint=="asiapacific"&&(name.contains("asia")||name.contains("pacific"))));
        let score=if matches{0}else if default.as_ref()==Some(&origin){1}else{2};
        scored.push((score,origin));
    }
    // The service's own default is also token-advertised by construction.
    if let Some(host)=default{
        if current.as_ref()!=Some(&host)&&!scored.iter().any(|(_,h)|h==&host){scored.push((1,host));}
    }
    scored.sort_by_key(|(priority,_)|*priority);
    let mut hosts=Vec::new();
    for (_,host) in scored{if !hosts.contains(&host){hosts.push(host);}if hosts.len()>=limit{break;}}
    hosts
}
#[cfg(test)]mod b427_cloud_tests{
    use super::*;
    const BR:&str="https://brs.core.gssv-play-prod.xboxlive.com";
    const AS:&str="https://sea.core.gssv-play-prod.xboxlive.com";
    const EU:&str="https://weu.core.gssv-play-prod.xboxlive.com";
    const E:&str="xCloud request failed with 400 Bad Request: Unexpected host format or region: brs, core: ASIAPACIFIC";
    #[test]fn narrow_rejection(){
        assert!(cloud_region_mismatch(E));
        assert!(!cloud_region_mismatch("xCloud request failed with 400 Bad Request: unknown"));
        assert!(!cloud_region_mismatch("xCloud request failed with 403 Forbidden: Unexpected host format or region"));
        assert!(!cloud_region_mismatch("xCloud request failed with 400 Bad Request: OfferingDoesNotContainTitle"));
        assert!(!cloud_region_mismatch("xCloud request failed with 400 Bad Request: Unexpected host origin OfferingAccessDenied"));
    }
    #[test]fn authorized_only_bounded(){
        let options=[("BrazilSouth",BR),("Europe",EU),("AsiaPacific",AS),("AsiaPacific","https://evil.test"),("AsiaPacific","https://sea.core.gssv-play-prodxhome.xboxlive.com"),("AsiaPacific","https://sea.core.gssv-play-prod.xboxlive.com@evil.test"),("AsiaPacific","https://sea.core.gssv-play-prod.xboxlive.com/path")];
        assert_eq!(cloud_retry_hosts(BR,EU,options,E,2),vec![AS.to_owned(),EU.to_owned()]);
        assert_eq!(cloud_retry_hosts(BR,EU,options,E,1),vec![AS.to_owned()]);
        assert!(cloud_retry_hosts(BR,BR,[("Brazil",BR)],E,2).is_empty());
        assert!(cloud_retry_hosts(BR,EU,options,"xCloud request failed with 400 Bad Request: unknown",2).is_empty());
    }
}

// B452 isolated tester build. Public examples reported in Day-OS/green-vita #2.
// The hints are only for the fixed GSSV login request; no proxy or media routing.
pub(crate) const B452_REGION_HINTS:[(&str,&str);2]=[("POLAND","45.134.212.66"),("BRAZIL","169.150.198.66")];
pub(crate) fn b452_invalid_country(status:u16,code:Option<&str>)->bool{status==403&&code==Some("InvalidCountry")}
pub(crate) fn cloud_probe_origin(host:&str)->Option<String>{cloud_origin(host)}
pub(crate) fn b452_probe_score(t:[u64;2])->u64{t[0].saturating_add(t[1])/2+t[0].abs_diff(t[1])}
pub(crate) fn b452_best_host<'a>(default:&str,advertised:impl IntoIterator<Item=&'a str>,scores:&[(String,u64)])->Option<String>{
 let default=cloud_origin(default)?;
 let mut best:Option<(u64,bool,String)>=None;
 for host in advertised{
  let Some(origin)=cloud_origin(host)else{continue;};
  let Some((_,score))=scores.iter().find(|(h,_)|cloud_origin(h).as_ref()==Some(&origin))else{continue;};
  let candidate=(*score,origin!=default,host.to_owned());
  if best.as_ref().is_none_or(|b|candidate<b.clone()){best=Some(candidate);}
 }
 Some(best.map_or(default,|x|x.2))
}
#[cfg(test)]mod b452_tests{use super::*;
 #[test]fn exact_country_only(){assert!(b452_invalid_country(403,Some("InvalidCountry")));for (s,c) in [(401,Some("InvalidCountry")),(400,Some("InvalidCountry")),(403,Some("OfferingAccessDenied")),(403,Some("DeviceTypeNotAllowed")),(403,None),(403,Some("invalidcountry"))]{assert!(!b452_invalid_country(s,c));}}
 #[test]fn ranked_own_offering_only(){let a="https://weu.core.gssv-play-prod.xboxlive.com";let b="https://uks.core.gssv-play-prod.xboxlive.com";let c="https://ins.core.gssv-play-prod.xboxlive.com";let evil="https://evil.test";let s=vec![(a.into(),100),(b.into(),90),(c.into(),10),(evil.into(),1)];assert_eq!(b452_best_host(a,[a,b,evil],&s),Some(b.into()));assert_eq!(b452_best_host(a,[a,b],&[]),Some(a.into()));assert_eq!(b452_best_host(a,[a,c],&s),Some(c.into()));assert_eq!(b452_probe_score([20,60]),80);assert!(cloud_probe_origin("https://weu.core.gssv-play-prod.xboxlive.com@evil.test").is_none());}
}
