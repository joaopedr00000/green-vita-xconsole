#[derive(Default)]
pub struct Stats{pub values:Vec<u64>}
impl Stats{
 pub fn add(&mut self,v:u64){self.values.push(v);}
 pub fn summary(&self)->String{
  let mut v=self.values.clone();v.sort_unstable();let n=v.len();
  if n==0{return "n=0".to_string();}
  let q=|p:usize|v[(n*p).div_ceil(100).saturating_sub(1).min(n-1)];
  format!("n={n} min_us={} avg_us={} median_us={} p95_us={} p99_us={} max_us={}",v[0],v.iter().map(|x|*x as u128).sum::<u128>()/n as u128,q(50),q(95),q(99),v[n-1])
 }
}
pub fn due_us(index:usize,fps:u64)->u64{index as u64*1_001_000/(fps*1000)*1000+(index as u64*1_001_000%(fps*1000))*1000/(fps*1000)}
// Rational 59.94 / 29.97 cadence, no accumulated rounded-period drift.
pub fn target_us(index:usize,fps:u64)->u64{index as u64*1_001_000_000/(fps*1000)}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn distributions(){let mut s=Stats::default();assert_eq!(s.summary(),"n=0");for i in (1..=100).rev(){s.add(i);}assert!(s.summary().contains("median_us=50 p95_us=95 p99_us=99 max_us=100"));}
 #[test]fn rational(){assert_eq!(target_us(60,60),1_001_000);assert_eq!(target_us(30,30),1_001_000);assert_eq!(target_us(0,60),0);assert_eq!(target_us(120,60),2_002_000);}
}
