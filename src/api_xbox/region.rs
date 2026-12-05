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
