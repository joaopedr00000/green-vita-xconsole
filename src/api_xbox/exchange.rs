//! Interpret signaling envelopes without exposing server bodies, SDP or ICE addresses.
use serde_json::Value;
pub(crate) fn has_error(v:&Value)->bool{
    let status=v.get("status");
    if status.and_then(Value::as_u64).is_some_and(|n|n>=400)
        || [status,v.get("state")].into_iter().flatten().filter_map(Value::as_str).any(|s|s.eq_ignore_ascii_case("failed")||s.eq_ignore_ascii_case("error")){return true;}
    let Some(e)=v.get("errorDetails").filter(|e|!e.is_null())else{return false;};
    // An empty error object or the service's null code/message placeholder
    // is not evidence of rejection. Unknown nonempty fields remain errors.
    match e{
        Value::Object(m)=>m.values().any(|x|!x.is_null()&&!x.as_str().is_some_and(|s|s.trim().is_empty())),
        Value::String(s)=>!s.trim().is_empty(),
        _=>true,
    }
}
pub(crate) fn pending(v:&Value)->bool{
    if has_error(v){return false;}
    let absent=match v.get("exchangeResponse"){None|Some(Value::Null)=>true,Some(Value::String(s))=>s.trim().is_empty()||s.trim()=="null",_=>false};
    absent&&(matches!(v.get("status").and_then(Value::as_u64),Some(202|204))
        || v.get("errorDetails").is_some()
        || v.get("exchangeResponse").is_some())
}
pub(crate) fn payload(v:&Value)->Option<Value>{
    match v.get("exchangeResponse")?{Value::String(s)=>serde_json::from_str(s).ok(),Value::Object(_)|Value::Array(_)=>v.get("exchangeResponse").cloned(),_=>None}
}
#[cfg(test)]mod tests{
    use super::*;use serde_json::json;
    #[test]fn null_placeholder_is_pending(){let v=json!({"errorDetails":{"code":null,"message":null}});assert!(!has_error(&v));assert!(pending(&v));}
    #[test]fn valid_answer_with_placeholder(){let v=json!({"errorDetails":{"code":null,"message":null},"exchangeResponse":"{\"sdp\":\"v=0\"}"});assert!(!has_error(&v));assert!(!pending(&v));assert_eq!(payload(&v).unwrap()["sdp"],"v=0");}
    #[test]fn real_errors_not_swallowed(){for v in [json!({"errorDetails":{"code":"Denied","message":null}}),json!({"errorDetails":{"code":null,"message":"failed"}}),json!({"status":403,"errorDetails":{"code":null,"message":null}}),json!({"state":"Failed","errorDetails":null})]{assert!(has_error(&v));assert!(!pending(&v));}}
    #[test]fn status_and_objects(){assert!(pending(&json!({"status":204})));assert!(pending(&json!({"status":202})));assert!(!pending(&json!({})));assert_eq!(payload(&json!({"exchangeResponse":{"sdp":"v=0"}})).unwrap()["sdp"],"v=0");assert!(!pending(&json!({"exchangeResponse":"bad json"})));}
}
