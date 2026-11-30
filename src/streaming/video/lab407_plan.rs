#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Flow{Nominal,Burst,Recorded,Down,Up,DownMid,UpMid,Round,DownBurst,UpBurst,Long,LongRound,StartSlow8,StartSlow16,StartSlow32}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Pace{None,Floor(u64),Adaptive,QueueAware,Immediate,FastUp,TransitionGap(u64),StartupGap(u64,usize)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Stamp{Cadence,Fixed60,Fixed30,Offset}
impl Flow{
    pub fn frames(self)->usize{match self{Self::Down|Self::Up|Self::DownMid|Self::UpMid|Self::DownBurst|Self::UpBurst=>240,Self::Round=>360,Self::LongRound=>720,Self::Long=>1800,_=>120}}
    pub fn phase(self,i:usize)->usize{match self{Self::Down|Self::Up|Self::DownBurst|Self::UpBurst=>usize::from(i>=120),Self::DownMid|Self::UpMid=>usize::from(i>=60),Self::Round=>(i/120).min(2),Self::LongRound=>i/120,Self::StartSlow8=>usize::from(i>=8),Self::StartSlow16=>usize::from(i>=16),Self::StartSlow32=>usize::from(i>=32),Self::Long=>i/300,_=>0}}
    pub fn fps(self,i:usize,base:u64)->u64{let p=self.phase(i);match self{Self::Down|Self::DownMid|Self::DownBurst|Self::Round|Self::LongRound=>if p%2==1{30}else{60},Self::Up|Self::UpMid|Self::UpBurst|Self::StartSlow8|Self::StartSlow16|Self::StartSlow32=>if p==0{30}else{60},_=>base}}
    pub fn gap(self,i:usize,base:u64,recorded:Option<&[u64]>)->u64{
        if i==0{return 0;}let n=1_000_000/self.fps(i,base);
        if self==Self::Recorded{return recorded.expect("recorded")[i];}
        if matches!(self,Self::Burst|Self::DownBurst|Self::UpBurst){if i%2==1{4000}else{2*n-4000}}else{n}
    }
}
pub(crate) fn period(fps:u64)->u64{if fps==60{16_667}else{33_333}}
#[derive(Default)]pub(crate) struct Adaptive{active:u64,slow:u8,fast:u8}
impl Adaptive{
    pub fn observe(&mut self,fps:u64)->u64{
        if self.active==0{self.active=60;}
        if fps==30{self.fast=0;self.slow=self.slow.saturating_add(1);if self.slow>=8{self.active=30;}}
        else{self.slow=0;self.fast=self.fast.saturating_add(1);if self.fast>=3{self.active=60;}}
        self.active
    }
}
pub(crate) fn min_gap(pace:Pace,fps:u64,submitted:usize,behind:u64)->u64{
    if submitted==0||pace==Pace::None{return 0;}
    let p=period(fps);
    let pct=match pace{Pace::None=>0,Pace::Floor(v)=>v,Pace::Adaptive|Pace::Immediate|Pace::FastUp=>90,Pace::TransitionGap(_)=>0,Pace::StartupGap(g,n)=>return if submitted<n{g}else{0},Pace::QueueAware=>if behind>p{60}else if fps==60{75}else{90}};
    if matches!(pace,Pace::TransitionGap(_)){return 0;}
    match submitted{1=>p.max(20_000),2..=15=>p,_=>p*pct/100}
}
pub(crate) fn stamps(previous:u64,fps:u64,mode:Stamp)->(u64,u64){
    let step=match mode{Stamp::Fixed60=>1500,Stamp::Fixed30=>3000,_=>90_000/fps};
    let pts=previous+step;
    // Offset case is equal PTS/DTS above the 32-bit wrap boundary, not
    // invented reorder or B-frame timestamps.
    (pts,pts)
}
pub(crate) fn aligned_offset(addr:usize,alignment:usize)->usize{if alignment<=1{0}else{(alignment-addr%alignment)%alignment}}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn phases(){assert_eq!(Flow::Down.fps(119,60),60);assert_eq!(Flow::Down.fps(120,60),30);assert_eq!(Flow::Up.fps(120,30),60);assert_eq!(Flow::Round.fps(240,60),60);assert_eq!(Flow::DownMid.fps(60,60),30);assert_eq!(Flow::DownBurst.gap(120,60,None)+Flow::DownBurst.gap(121,60,None),66666);}
    #[test]fn hysteresis(){let mut a=Adaptive::default();for _ in 0..7{assert_eq!(a.observe(30),60);}assert_eq!(a.observe(30),30);for _ in 0..2{assert_eq!(a.observe(60),30);}assert_eq!(a.observe(60),60);}
    #[test]fn pacing(){assert_eq!(min_gap(Pace::None,60,10,0),0);assert_eq!(min_gap(Pace::Floor(70),30,16,0),23333);assert_eq!(min_gap(Pace::QueueAware,30,16,40000),19999);}
    #[test]fn alignment(){for n in [16,64,256,4096]{for addr in [1,7,64,4096,9191]{assert_eq!((addr+aligned_offset(addr,n))%n,0);}}}
    #[test]fn timestamps(){assert_eq!(stamps(1500,30,Stamp::Cadence),(4500,4500));assert_eq!(stamps(1500,30,Stamp::Fixed60),(3000,3000));}
}

#[cfg(test)]
mod b408_tests {
 use super::*;
 #[test]fn long_round_has_six_phases(){for i in 0..720{assert_eq!(Flow::LongRound.phase(i),i/120);assert_eq!(Flow::LongRound.fps(i,60),if (i/120)%2==0{60}else{30});}}
 #[test]fn slow_start_boundary(){for (flow,n) in [(Flow::StartSlow8,8),(Flow::StartSlow16,16),(Flow::StartSlow32,32)]{assert_eq!(flow.fps(n-1,60),30);assert_eq!(flow.fps(n,60),60);assert_eq!(flow.gap(n,60,None),16666);}}
 #[test]fn new_pacing(){assert_eq!(min_gap(Pace::StartupGap(33333,8),60,7,0),33333);assert_eq!(min_gap(Pace::StartupGap(33333,8),60,8,0),0);assert_eq!(min_gap(Pace::Floor(50),30,16,0),16666);assert_eq!(min_gap(Pace::Floor(65),30,16,0),21666);assert_eq!(min_gap(Pace::TransitionGap(50000),30,120,0),0);}
}

// B410 pull scheduler: never inserts an artificial PTS or submits a real AU early.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Pull{Off,Floor{hold:usize,delay:u64},End{delay:u64},Recovery{extra:usize,delay:u64}}
impl Pull{
 pub fn delay(self)->u64{match self{Self::Off=>0,Self::Floor{delay,..}|Self::End{delay}|Self::Recovery{delay,..}=>delay}}
 pub fn permits(self,submitted:usize,count:usize,pending:usize,fps:u64)->bool{
  if pending==0{return false;}
  match self{
   Self::Off=>false,
   Self::End{..}=>submitted==count,
   Self::Floor{hold,..}=>submitted>=16&&pending>hold,
   Self::Recovery{extra,..}=>submitted>=16&&pending>(if fps==60{3}else{2})+extra
  }
 }
 pub fn max_attempts(self)->usize{if matches!(self,Self::End{..}){4}else{1}}
}
#[cfg(test)]mod b410_tests{
 use super::*;
 #[test]fn pulls_never_count_as_input(){let p=Pull::Floor{hold:2,delay:1000};assert!(!p.permits(15,120,3,60));assert!(p.permits(16,120,3,60));assert!(!p.permits(16,120,2,60));assert_eq!(p.max_attempts(),1);}
 #[test]fn recovery_guard(){let p=Pull::Recovery{extra:1,delay:0};assert!(!p.permits(120,240,4,60));assert!(p.permits(120,240,5,60));assert!(p.permits(120,240,4,30));}
 #[test]fn end_only(){let p=Pull::End{delay:5000};assert!(!p.permits(119,120,4,60));assert!(p.permits(120,120,3,60));assert!(!p.permits(120,120,0,60));assert_eq!(p.max_attempts(),4);}
}
