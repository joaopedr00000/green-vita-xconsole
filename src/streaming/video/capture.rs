//! Explicit one-shot local capture. No network, credentials or disk I/O on decode thread.
use std::io::Write;
const MAX_AUS:usize=120;
const MAX_BYTES:usize=4*1024*1024;
pub(super) struct Capture{bytes:Vec<u8>,count:usize,id:u64,active:bool}
impl Capture{
    pub fn new(id:u64,active:bool)->Self{Self{bytes:Vec::new(),count:0,id,active}}
    pub fn copy_input(&self,data:&[u8])->Option<Vec<u8>>{
        if self.active&&self.count<MAX_AUS&&self.bytes.len().saturating_add(data.len()).saturating_add(48)<=MAX_BYTES{Some(data.to_vec())}else{None}
    }
    pub fn record(&mut self,data:Option<Vec<u8>>,rtp:u32,pts:u64,gap:u64,period:u64,mask:u32,slot:u32){
        if !self.active{return;}
        let Some(data)=data else{self.finish();return;};
        self.bytes.extend((data.len() as u32).to_le_bytes());self.bytes.extend(rtp.to_le_bytes());self.bytes.extend(pts.to_le_bytes());self.bytes.extend(gap.to_le_bytes());self.bytes.extend(period.to_le_bytes());self.bytes.extend(mask.to_le_bytes());self.bytes.extend(slot.to_le_bytes());self.bytes.extend(data);
        self.count+=1;if self.count>=MAX_AUS{self.finish();}
    }
    fn finish(&mut self){
        self.active=false;if self.count==0{return;}
        let data=std::mem::take(&mut self.bytes);let count=std::mem::take(&mut self.count);let id=self.id;
        let result=std::thread::Builder::new().name("avc-capture-writer".into()).spawn(move||{
            let dir="ux0:data/xcloud-rust/avc-captures";
            let epoch=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
            let path=format!("{dir}/capture-b356-{epoch}-{id}.bin");
            let result=(||->std::io::Result<()>{std::fs::create_dir_all(dir)?;let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;file.write_all(b"GVAVCAP1")?;file.write_all(&(count as u32).to_le_bytes())?;file.write_all(&data)?;file.flush()})();
            crate::diagnostics::step("avc_capture",if result.is_ok(){"LOCAL_SAVED"}else{"WRITE_FAILED"});
        });
        if result.is_err(){crate::diagnostics::step("avc_capture","WRITER_FAILED");}
    }
}
impl Drop for Capture{fn drop(&mut self){self.finish();}}
