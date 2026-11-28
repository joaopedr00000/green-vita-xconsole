//! Shared favorites, independent of both engine settings files.
use std::{collections::BTreeSet,fs,io::Write};
const ROOT:&str="ux0:data/xcloud-rust";
const PATH:&str="ux0:data/xcloud-rust/favorites.json";
const BACKUP:&str="ux0:data/xcloud-rust/favorites.backup";
const STAGE:&str="ux0:data/xcloud-rust/favorites.stage";
pub(crate) fn load()->BTreeSet<String>{
    for p in [PATH,BACKUP]{if let Ok(b)=fs::read(p){if let Ok(v)=serde_json::from_slice(&b){return v;}}}
    BTreeSet::new()
}
pub(crate) fn save(v:&BTreeSet<String>)->anyhow::Result<()>{
    fs::create_dir_all(ROOT)?;
    let _=fs::remove_file(STAGE);
    let mut f=fs::OpenOptions::new().create_new(true).write(true).open(STAGE)?;
    f.write_all(&serde_json::to_vec(v)?)?;f.sync_all()?;drop(f);
    if std::path::Path::new(PATH).exists(){let _=fs::remove_file(BACKUP);fs::rename(PATH,BACKUP)?;}
    if let Err(e)=fs::rename(STAGE,PATH){if !std::path::Path::new(PATH).exists(){let _=fs::rename(BACKUP,PATH);}return Err(e.into());}
    let _=fs::remove_file(BACKUP);Ok(())
}
