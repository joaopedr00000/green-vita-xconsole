//! Bounded retry policy for startup token exchanges.
pub(crate) const MAX_ATTEMPTS:usize=3;
pub(crate) fn retry_delay_ms(attempt:usize,status:Option<u16>,retry_after:Option<&str>)->Option<u64>{
    if attempt==0 || attempt>=MAX_ATTEMPTS{return None;}
    if !matches!(status,None|Some(408|429|500|502|503|504)){return None;}
    let default=(if status==Some(429){2000u64}else{750u64})*(1u64<<(attempt-1));
    match retry_after{
        None=>Some(default),
        // Do not retry early if a server requests a longer delay or an HTTP-date.
        Some(raw)=>raw.trim().parse::<u64>().ok().filter(|seconds|*seconds<=10)
            .map(|seconds|default.max(seconds*1000)),
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn bounded_transient_retry(){
        assert_eq!(retry_delay_ms(1,None,None),Some(750));
        assert_eq!(retry_delay_ms(2,Some(503),None),Some(1500));
        assert_eq!(retry_delay_ms(3,Some(503),None),None);
    }
    #[test]fn respects_rate_limits(){
        assert_eq!(retry_delay_ms(1,Some(429),None),Some(2000));
        assert_eq!(retry_delay_ms(2,Some(429),Some("8")),Some(8000));
        assert_eq!(retry_delay_ms(1,Some(429),Some("60")),None);
        assert_eq!(retry_delay_ms(1,Some(503),Some("Thu, 26 Nov 2026 23:30:00 GMT")),None);
    }
    #[test]fn permanent_errors_not_retried(){
        for status in [400,401,403,404,405,501]{assert_eq!(retry_delay_ms(1,Some(status),None),None);}
    }
}

// RC5: only exact cloud geographic rejection permits a retry.
pub(crate) fn regional_retry_allowed(offering:&str,status:u16,error:&serde_json::Value)->bool{
    matches!(offering,"xgpuweb"|"xgpuwebf2p")&&status==403&&error.get("code").and_then(serde_json::Value::as_str)==Some("InvalidCountry")
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct RegionHint{pub market:&'static str,pub ip:&'static str}
// BR/JP/KR/PL/US: Better xCloud public hints. IN/AU/MX/AR: public
// hosting GeoIP examples, experimental; never connect to these IPs.
const BR:RegionHint=RegionHint{market:"BR",ip:"169.150.198.66"};
const JP:RegionHint=RegionHint{market:"JP",ip:"138.199.21.239"};
const KR:RegionHint=RegionHint{market:"KR",ip:"121.125.60.151"};
const PL:RegionHint=RegionHint{market:"PL",ip:"45.134.212.66"};
const US:RegionHint=RegionHint{market:"US",ip:"143.244.47.65"};
const IN:RegionHint=RegionHint{market:"IN",ip:"34.93.10.82"};
const AU:RegionHint=RegionHint{market:"AU",ip:"34.151.155.134"};
const MX:RegionHint=RegionHint{market:"MX",ip:"142.250.215.234"};
const AR:RegionHint=RegionHint{market:"AR",ip:"200.58.119.215"};
pub(crate) fn trace_country(trace:&str)->Option<String>{
    if trace.len()>4096{return None;}
    let mut values=trace.lines().filter_map(|l|l.strip_prefix("loc="));
    let c=values.next()?;
    if values.next().is_some()||c.len()!=2||!c.bytes().all(|b|b.is_ascii_uppercase())||c=="XX"{return None;}
    Some(c.to_owned())
}
// Coarse geography, not measured RTT. Never spoof an officially supported
// country, even if geography providers disagree. No random unknown fallback.
pub(crate) fn nearby_region_hints(country:&str)->&'static [RegionHint]{
    match country{
        "AR"|"AU"|"AT"|"BE"|"BR"|"CA"|"CZ"|"DK"|"FI"|"FR"|"DE"|"HU"|"IN"|"IE"|"IT"|"JP"|"MX"|"NL"|"NZ"|"NO"|"PL"|"PT"|"SK"|"KR"|"ES"|"SE"|"CH"|"GB"|"US"=>&[],
        "SA"|"AE"|"BH"|"KW"|"QA"|"OM"|"YE"|"IQ"|"IR"|"JO"|"PS"|"IL"|"SY"|"LB"|"AF"|"PK"|"KZ"|"KG"|"TJ"|"TM"|"UZ"=>&[IN,PL],
        "BD"|"BT"|"NP"|"LK"|"MV"|"MM"|"TH"|"KH"|"LA"=>&[IN,KR],
        "AL"|"AD"|"BA"|"BG"|"BY"|"CY"|"EE"|"FO"|"GI"|"GR"|"HR"|"IS"|"LI"|"LT"|"LU"|"LV"|"MC"|"MD"|"ME"|"MK"|"MT"|"RO"|"RS"|"RU"|"SI"|"SM"|"TR"|"UA"|"VA"|"XK"|"AM"|"AZ"|"GE"|"AX"|"GG"|"IM"|"JE"|"SJ"|"DZ"|"EG"|"EH"|"LY"|"MA"|"TN"|"BF"|"BJ"|"CI"|"CV"|"GH"|"GM"|"GN"|"GW"|"LR"|"ML"|"MR"|"NE"|"NG"|"SN"|"SL"|"TG"|"TD"|"CM"|"CF"|"CG"|"CD"|"GQ"|"GA"|"ST"|"SH"=>&[PL,IN],
        "AO"|"BI"|"BW"|"DJ"|"ER"|"ET"|"KE"|"KM"|"LS"|"MG"|"MU"|"MW"|"MZ"|"NA"|"RE"|"RW"|"SC"|"SD"|"SO"|"SS"|"SZ"|"TZ"|"UG"|"YT"|"ZA"|"ZM"|"ZW"|"IO"|"TF"=>&[IN,PL],
        "CN"|"HK"|"MO"|"MN"|"KP"|"TW"|"VN"|"PH"=>&[KR,JP],
        "SG"|"MY"|"BN"|"CC"|"CX"=>&[IN,AU],
        "ID"|"TL"|"PG"|"NC"|"FJ"|"SB"|"VU"|"WS"|"TO"|"TV"|"NR"|"KI"|"CK"|"NU"|"TK"|"WF"|"NF"|"PN"|"PF"|"AS"=>&[AU,JP],
        "GU"|"MP"|"FM"|"MH"|"PW"=>&[JP,AU],
        "BZ"|"GT"|"HN"|"SV"|"NI"|"CR"|"PA"|"CU"|"JM"|"KY"|"HT"|"DO"|"TC"=>&[MX,US],
        "AG"|"AI"|"AW"|"BB"|"BL"|"BM"|"BQ"|"BS"|"CW"|"DM"|"GD"|"GP"|"KN"|"LC"|"MF"|"MQ"|"MS"|"PR"|"SX"|"TT"|"VC"|"VG"|"VI"|"GL"|"PM"|"UM"=>&[US,MX],
        "CO"|"VE"|"GY"|"SR"|"GF"|"EC"|"PE"=>&[BR,MX],
        "BO"|"CL"|"PY"|"UY"|"FK"|"GS"=>&[AR,BR],
        _=>&[],
    }
}
// Select only positively identified, token-advertised cloud hosts.
pub(crate) fn near_market_host<'a>(market:&str,default:&str,regions:impl IntoIterator<Item=(&'a str,&'a str)>)->Option<&'a str>{
    let mut first=None;
    for(name,host)in regions{
        let Some(p)=host.strip_prefix("https://").and_then(|h|h.trim_end_matches('/').strip_suffix(".core.gssv-play-prod.xboxlive.com"))else{continue;};
        if p.is_empty()||p.len()>16||!p.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'){continue;}
        let n:String=name.chars().filter(|c|c.is_ascii_alphanumeric()).map(|c|c.to_ascii_lowercase()).collect();
        let matched=match market{
            "IN"=>n.contains("india"),"JP"=>n.contains("japan"),"KR"=>n.contains("korea"),"AU"=>n.contains("australia"),"BR"=>n.contains("brazil"),"MX"=>n.contains("mexico"),
            "AR"=>n.contains("argentina")||n.contains("chile"),
            "PL"=>["europe","poland","germany","sweden","uk","unitedkingdom"].iter().any(|v|n.contains(*v)),
            "US"=>n.starts_with("us")||n.ends_with("us")||n.contains("unitedstates"),_=>false
        };
        if matched{if host==default{return Some(host);}if first.is_none(){first=Some(host);}}
    }
    first
}
#[cfg(test)]
mod regional_tests{
    use super::*;use serde_json::json;
    #[test]fn only_explicit_rejection(){
        for o in ["xgpuweb","xgpuwebf2p"]{assert!(regional_retry_allowed(o,403,&json!({"code":"InvalidCountry"})));}
        for o in ["xhome","xgpuconsole","unknown"]{assert!(!regional_retry_allowed(o,403,&json!({"code":"InvalidCountry"})));}
        for s in [200,400,401,404,429,500,503]{assert!(!regional_retry_allowed("xgpuweb",s,&json!({"code":"InvalidCountry"})));}
        for e in [json!({}),json!(null),json!({"message":"InvalidCountry"}),json!({"code":"OfferingAccessDenied"}),json!({"code":"DeviceTypeNotAllowed"}),json!({"code":"InvalidCountryOther"})]{assert!(!regional_retry_allowed("xgpuweb",403,&e));}
    }
    #[test]fn regional_candidates(){
        for (c,m) in [("SA","IN"),("AE","IN"),("PK","IN"),("UA","PL"),("TW","KR"),("GU","JP"),("ID","AU"),("CL","AR"),("CO","BR"),("GT","MX"),("PR","US")]{assert_eq!(nearby_region_hints(c)[0].market,m);assert!(nearby_region_hints(c).len()<=2);}
        for c in ["AR","AU","AT","BE","BR","CA","CZ","DK","FI","FR","DE","HU","IN","IE","IT","JP","MX","NL","NZ","NO","PL","PT","SK","KR","ES","SE","CH","GB","US","XX","ZZ",""]{assert!(nearby_region_hints(c).is_empty());}
    }
    #[test]fn trace_and_advertised_hosts(){
        assert_eq!(trace_country("ip=192.0.2.1\nloc=SA\ncolo=RUH\n").as_deref(),Some("SA"));
        for s in ["","loc=XX","loc=T1","loc=sa","loc=SA\nloc=BR","loc=SA/path","country=SA"]{assert!(trace_country(s).is_none());}
        let i="https://inc.core.gssv-play-prod.xboxlive.com";let b="https://brs.core.gssv-play-prod.xboxlive.com";
        assert_eq!(near_market_host("IN",b,[("BrazilSouth",b),("CentralIndia",i)]),Some(i));
        assert_eq!(near_market_host("IN",b,[("BrazilSouth",b),("CentralIndia","https://inc.core.gssv-play-prod.xboxlive.com@evil.test")]),None);
    }
}
