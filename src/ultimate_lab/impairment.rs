#[derive(Clone,Copy,Debug)]
pub struct Profile{pub loss_per_mille:u64,pub jitter_us:u64,pub hiccup_us:u64,pub retry_us:Option<u64>,pub seed:u64}
fn mix(mut x:u64)->u64{x^=x>>30;x=x.wrapping_mul(0xbf58476d1ce4e5b9);x^=x>>27;x=x.wrapping_mul(0x94d049bb133111eb);x^(x>>31)}
pub fn release(p:Profile,ordinal:u64,due:u64,anchor:u64)->Option<(u64,bool)>{
 let random=mix(ordinal.wrapping_add(p.seed));
 let lost=random%1000<p.loss_per_mille;
 let delay=if p.jitter_us==0{0}else{mix(random)%(p.jitter_us+1)};
 let base=if due>=anchor&&due<anchor+p.hiccup_us{anchor+p.hiccup_us}else{due};
 if lost{p.retry_us.map(|r|(base.saturating_add(delay).saturating_add(r),true))}else{Some((base.saturating_add(delay),false))}
}
#[cfg(test)]mod tests{use super::*;#[test]fn deterministic_bounds(){let p=Profile{loss_per_mille:1000,jitter_us:0,hiccup_us:120,retry_us:Some(20),seed:1};assert_eq!(release(p,1,110,100),Some((240,true)));assert_eq!(release(Profile{retry_us:None,..p},1,110,100),None);assert_eq!(release(Profile{loss_per_mille:0,..p},1,110,100),Some((220,false)));assert_eq!(release(Profile{loss_per_mille:0,..p},1,250,100),Some((250,false)));}}
