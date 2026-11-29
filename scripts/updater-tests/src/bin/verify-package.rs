#[path="../../../../src/update_package.rs"]
mod update_package;
use std::{fs::File,io::Read};
fn main()->anyhow::Result<()>{
 let a:Vec<_>=std::env::args().collect();assert_eq!(a.len(),3);
 let mut f=File::open(&a[1])?;let m=update_package::manifest(&mut f,&a[2])?;
 let mut b=[0u8;32768];
 for e in &m.files{let mut remain=e.size;let mut h=ring::digest::Context::new(&ring::digest::SHA256);while remain>0{let n=remain.min(b.len()as u64)as usize;f.read_exact(&mut b[..n])?;h.update(&b[..n]);remain-=n as u64;}assert_eq!(update_package::hex(h.finish().as_ref()),e.sha256);}
 assert_eq!(f.read(&mut b)?,0);println!("Validated actual release package: {}",m.version);Ok(())
}
