#[path="../src/streaming/video/lab_fixture.rs"] mod lab_fixture;
#[path="../src/streaming/video/lab_transform.rs"] mod lab_transform;
use std::io::Write;
fn main(){
    use lab_transform::{Aud,Payload,VARIANTS,prepare};
    let a=std::env::args().collect::<Vec<_>>();assert_eq!(a.len(),3);
    let data=std::fs::read(&a[1]).unwrap();let f=lab_fixture::parse(&data).unwrap();
    let (aud,payload)=match a[2].as_str(){
        "BASE"=>(Aud::Original,Payload::Original),"AUD"=>(Aud::Insert,Payload::Original),
        name=>{let &(_,a,p)=VARIANTS.iter().find(|(n,_,_)|*n==name).expect("variant");(a,p)}
    };
    let stdout=std::io::stdout();let mut w=stdout.lock();
    for(i,au)in f.aus.iter().enumerate(){w.write_all(&prepare(au,aud,payload,i).unwrap()).unwrap();}
}
