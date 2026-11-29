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
