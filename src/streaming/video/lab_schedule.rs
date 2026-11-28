//! Independent gap/PTS schedules. No decoder API or wall-clock assumptions.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode{Nominal,B5,PostIdr,Burst,Transition}
impl Mode{
    pub fn label(self)->&'static str{match self{Self::Nominal=>"NOMINAL",Self::B5=>"B5",Self::PostIdr=>"POST_IDR",Self::Burst=>"BURST",Self::Transition=>"60_30_60"}}
    pub fn rate(self,base:u64,index:usize)->u64{if self==Self::Transition&&(40..80).contains(&index){30}else{base}}
    pub fn gap(self,base:u64,index:usize,previous_idr:bool)->u64{
        if index==0{return 0;}
        let p=if self.rate(base,index)==60{16_667}else{33_333};
        match self{
            Self::Nominal|Self::Transition=>p,
            Self::B5=>match index{1=>p.max(20_000),2..=15=>p,_=>p*9/10},
            Self::PostIdr=>if previous_idr{if base==60{33_333}else{50_000}}else{p},
            Self::Burst=>if index%2==1{4_000}else{2*p-4_000},
        }
    }
    pub fn pts_step(self,base:u64,index:usize)->u64{90_000/self.rate(base,index)}
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn schedules(){assert_eq!(Mode::B5.gap(60,1,true),20_000);assert_eq!(Mode::B5.gap(60,16,false),15_000);assert_eq!(Mode::PostIdr.gap(60,3,true),33_333);assert_eq!(Mode::PostIdr.gap(30,4,true),50_000);assert_eq!(Mode::Burst.gap(60,1,false)+Mode::Burst.gap(60,2,false),33_334);assert_eq!(Mode::Transition.pts_step(60,40),3000);assert_eq!(Mode::Transition.pts_step(60,80),1500);}
}
