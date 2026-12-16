//! Durable retry queue for failed remote assets. Targets are local IDs, never
//! supplied by the retry client. Download first, recheck ownership in transaction.
use crate::{ApiError,ApiResult,App,auth,media,writes,item_pack::{self,Asset,Pack,Item,Options,Selection,Choice},item_pack_remote::{self,FailedAsset,Progress}};
use axum::{Router,Json,Extension,extract::Path,http::HeaderMap,routing::{get,post}};
use rusqlite::{Connection,params,OptionalExtension};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};
type Result<T>=std::result::Result<T,ApiError>;
fn bad(s:&str)->ApiError{ApiError::Validation("pack".into(),s.into())}
pub(crate) const LIMIT:usize=128;
#[derive(Clone,Debug,Serialize,Deserialize)]
pub(crate) struct Pending{pub id:i64,pub item_id:Option<i64>,pub vendor_id:Option<i64>,pub kind:String,pub asset:Asset,pub reason:String,pub title:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Retry{pub ids:Vec<i64>}
impl Retry{pub fn check(&self)->Result<()>{if self.ids.is_empty()||self.ids.len()>LIMIT||self.ids.iter().any(|id|*id<=0)||self.ids.iter().collect::<BTreeSet<_>>().len()!=self.ids.len(){return Err(bad("Invalid retry selection"))}Ok(())}}
pub(crate) type Entry=(Option<i64>,Option<i64>,&'static str,String,String,&'static str);
pub(crate) fn entries(item:i64,vendor:Option<i64>,index:usize,failures:&[FailedAsset])->Result<Vec<Entry>>{
    let mut out=Vec::new();
    for r in failures.iter().filter(|r|r.index==index&&r.reason!="disabled"){
        let (i,v,kind)=match r.kind{0=>(Some(item),None,"image"),1=>(Some(item),None,"file"),2=>{let Some(v)=vendor else{continue};(None,Some(v),"vendor_logo")},_=>return Err(ApiError::Internal)};
        let asset=serde_json::to_string(&r.asset).map_err(|_|ApiError::Internal)?;
        let key=crate::data_packs::image_hash(asset.as_bytes());
        out.push((i,v,kind,asset,key,r.reason));
    }Ok(out)
}
pub(crate) fn enqueue(c:&Connection,o:i64,item:i64,vendor:Option<i64>,index:usize,failures:&[FailedAsset])->Result<()>{
    for(i,v,kind,asset,key,reason)in entries(item,vendor,index,failures)?{
        if let Some(v)=v{if c.query_row("SELECT logo_id IS NOT NULL FROM vendor WHERE id=?1 AND user_id=?2",params![v,o],|r|r.get::<_,bool>(0))?{continue}}
        c.execute("INSERT INTO import_pending_asset(user_id,item_id,vendor_id,kind,asset,source_key,reason) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT DO NOTHING",params![o,i,v,kind,asset,key,reason])?;
    }Ok(())
}
const SQL:&str="SELECT p.id,p.item_id,p.vendor_id,p.kind,p.asset,p.reason,COALESCE(i.title,v.title) FROM import_pending_asset p LEFT JOIN item i ON i.id=p.item_id AND i.user_id=p.user_id AND i.deleted_at IS NULL LEFT JOIN vendor v ON v.id=p.vendor_id AND v.user_id=p.user_id AND v.deleted_at IS NULL WHERE p.user_id=?1 AND (i.id IS NOT NULL OR v.id IS NOT NULL)";
pub(crate) fn parse_row(id:i64,item_id:Option<i64>,vendor_id:Option<i64>,kind:String,raw:String,reason:String,title:String)->Result<Pending>{
    let asset:Asset=serde_json::from_str(&raw).map_err(|_|bad("Invalid queued asset"))?;
    if !matches!(kind.as_str(),"image"|"file"|"vendor_logo")||asset.url.is_none()||!item_pack::asset_ok(&asset,if kind=="file"{1000}else{255}){return Err(bad("Invalid queued asset"))}
    Ok(Pending{id,item_id,vendor_id,kind,asset,reason,title})
}
fn read_row(r:&rusqlite::Row<'_>)->rusqlite::Result<(i64,Option<i64>,Option<i64>,String,String,String,String)>{Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))}
fn convert(r:(i64,Option<i64>,Option<i64>,String,String,String,String))->Result<Pending>{parse_row(r.0,r.1,r.2,r.3,r.4,r.5,r.6)}
fn one(c:&Connection,o:i64,id:i64)->Result<Option<Pending>>{
    c.query_row(&format!("{SQL} AND p.id=?2"),params![o,id],read_row).optional()?.map(convert).transpose()
}
fn listing(c:&Connection,o:i64)->Result<Vec<Pending>>{
    let mut s=c.prepare(&format!("{SQL} ORDER BY p.id LIMIT {LIMIT}"))?;
    let rows=s.query_map([o],read_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(convert).collect()
}
pub(crate) fn summaries(rows:&[Pending])->Value{
    json!(rows.iter().map(|r|json!({"id":r.id,"kind":r.kind,"item_id":r.item_id,"vendor_id":r.vendor_id,"title":r.title,"name":r.asset.name,"reason":r.reason})).collect::<Vec<_>>())
}
pub(crate) async fn download(rows:&[Pending],progress:&Progress)->Result<(Pack,BTreeMap<usize,&'static str>)>{
    let mut pack=Pack{items:Vec::new(),catalog:Vec::new(),assets:BTreeMap::new()};
    for r in rows{
        let mut x=Item{title:r.title.clone(),title_print:None,category_path:vec![],vendor:None,vendor_logo:None,properties:vec![],images:vec![],files:vec![]};
        match r.kind.as_str(){"image"=>x.images.push(r.asset.clone()),"file"=>x.files.push(r.asset.clone()),"vendor_logo"=>x.vendor_logo=Some(r.asset.clone()),_=>return Err(ApiError::Internal)}
        pack.items.push(x);
    }
    let sel=Selection{options:Options::default(),selected:(0..rows.len()).map(|index|Choice{index,category_path:vec![]}).collect(),create_categories:false,download_remote:true,skip_unavailable:true,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()};
    let failed=item_pack_remote::prepare(&mut pack,&sel,progress).await?;
    Ok((pack,failed.into_iter().map(|r|(r.index,r.reason)).collect()))
}
pub(crate) fn downloaded<'a>(pack:&'a Pack,index:usize,kind:&str)->Result<(&'a Asset,&'a [u8])>{
    let x=pack.items.get(index).ok_or(ApiError::Internal)?;
    let a=match kind{"image"=>x.images.first(),"file"=>x.files.first(),"vendor_logo"=>x.vendor_logo.as_ref(),_=>None}.ok_or(ApiError::Internal)?;
    let bytes=pack.assets.get(&a.sha256).ok_or(ApiError::Internal)?;
    Ok((a,bytes))
}
fn apply(c:&Connection,o:i64,rows:Vec<Pending>,pack:Pack,failed:BTreeMap<usize,&'static str>,storage:&media::ImageStore,agent:&str,progress:&Progress)->ApiResult{
    let mut completed=0;let mut remaining=0;let mut skipped=0;
    for(index,r)in rows.iter().enumerate(){
        progress.check()?;progress.set("saving",index,rows.len(),Some(&r.asset.name));
        let Some(current)=one(c,o,r.id)?else{skipped+=1;continue};
        if current.item_id!=r.item_id||current.vendor_id!=r.vendor_id||current.kind!=r.kind||current.asset.url!=r.asset.url||current.asset.sha256!=r.asset.sha256{skipped+=1;continue}
        let already=if let Some(v)=r.vendor_id{c.query_row("SELECT logo_id IS NOT NULL FROM vendor WHERE id=?1 AND user_id=?2",params![v,o],|r|r.get::<_,bool>(0))?}else{false};
        if !already{
            if let Some(reason)=failed.get(&index){c.execute("UPDATE import_pending_asset SET reason=?1 WHERE user_id=?2 AND id=?3",params![reason,o,r.id])?;remaining+=1;continue}
            let(a,b)=downloaded(&pack,index,&r.kind)?;
            match r.kind.as_str(){
                "file"=>{
                    let id=r.item_id.ok_or(ApiError::Internal)?;
                    let result=crate::item_files::persist(c,o,id,storage,crate::item_files::prepare(a.name.clone(),b.to_vec())?,agent)?;
                    if result["attached"]==true{c.execute("UPDATE item_file SET description=?1 WHERE id=?2 AND item_id=?3",params![a.description,result["data"]["id"].as_i64().ok_or(ApiError::Internal)?,id])?;}
                },
                "image"=>{
                    let id=r.item_id.ok_or(ApiError::Internal)?;
                    let img=crate::image_write::persist_in(c,o,storage,&a.name,b,crate::image_write::inspect(b)?)?;
                    crate::image_write::attach_input_as(c,o,o,"item",id,&json!([{"id":img["id"],"alt":a.description}]),agent)?;
                },
                "vendor_logo"=>{
                    let id=r.vendor_id.ok_or(ApiError::Internal)?;
                    let img=crate::image_write::persist_in(c,o,storage,&a.name,b,crate::image_write::inspect(b)?)?;
                    crate::image_write::set_logo(c,o,id,Some(img["id"].as_i64().ok_or(ApiError::Internal)?),agent)?;
                },_=>return Err(ApiError::Internal),
            }
        }
        c.execute("DELETE FROM import_pending_asset WHERE user_id=?1 AND id=?2",params![o,r.id])?;completed+=1;
    }
    progress.begin_commit()?;Ok(json!({"completed":completed,"remaining":remaining,"skipped":skipped}))
}
async fn list(auth::Scoped(a):auth::Scoped)->Result<Json<Value>>{
    a.read(move|c,o|Ok(summaries(&listing(c,o)?))).await
}
async fn dismiss(auth::Scoped(a):auth::Scoped,Path(id):Path<i64>)->Result<Json<Value>>{
    Ok(Json(writes::run(a,move|c,o|{c.execute("DELETE FROM import_pending_asset WHERE user_id=?1 AND id=?2",params![o,id])?;Ok(json!({"ok":true}))}).await?))
}
async fn retry(auth::Scoped(a):auth::Scoped,r:Option<Extension<crate::system::Runtime>>,h:HeaderMap,Json(req):Json<Retry>)->Result<Json<Value>>{
    req.check()?;
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or_else(||bad("File storage unavailable"))?;
    let job=item_pack_remote::Job::start(a.owner,a.request_token.clone(),&h)?;
    let Json(v)=a.read(move|c,o|{
        let mut rows=Vec::new();for id in req.ids{rows.push(one(c,o,id)?.ok_or(ApiError::Missing)?);}
        Ok(json!(rows))
    }).await?;
    let rows:Vec<Pending>=serde_json::from_value(v).map_err(|_|ApiError::Internal)?;
    let(pack,failed)=download(&rows,&job.progress).await?;
    let p=job.progress.clone();let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|apply(c,o,rows,pack,failed,&storage,&agent,&p)).await?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/item-packs/pending",get(list)).route("/item-packs/pending/{id}",axum::routing::delete(dismiss)).route("/item-packs/retry",post(retry))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn queue_deduplicates_and_is_scoped(){
        let c=crate::tests::fixture();
        let a=Asset{sha256:String::new(),name:"datasheet.pdf".into(),description:None,url:Some("https://example.com/data.pdf".into())};
        let f=FailedAsset{index:0,kind:1,asset:a,reason:"download"};
        enqueue(&c,1,1,None,0,&[f.clone(),f]).unwrap();
        assert_eq!(listing(&c,1).unwrap().len(),1);assert!(listing(&c,2).unwrap().is_empty());
        assert_eq!(summaries(&listing(&c,1).unwrap())[0]["name"],"datasheet.pdf");
        assert!(summaries(&listing(&c,1).unwrap())[0].get("asset").is_none());
    }
    #[test]fn retry_attaches_existing_item_without_creating_cards(){
        let mut c=crate::tests::fixture();
        let data=b"%PDF-1.4 test document".to_vec();
        let h=crate::data_packs::image_hash(&data);
        let remote=Asset{sha256:h.clone(),name:"datasheet.pdf".into(),description:Some("Test document".into()),url:Some("https://example.com/data.pdf".into())};
        enqueue(&c,1,1,None,0,&[FailedAsset{index:0,kind:1,asset:remote.clone(),reason:"download"}]).unwrap();
        let rows=listing(&c,1).unwrap();
        let dir=std::env::temp_dir().join(format!("homestore-item-retry-{}",crate::item_write::fresh_code().unwrap()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage=media::ImageStore::Local(dir.canonicalize().unwrap());
        let local=Asset{url:None,..remote};
        let pack=||Pack{items:vec![Item{title:"Retry".into(),title_print:None,category_path:vec![],vendor:None,vendor_logo:None,properties:vec![],images:vec![],files:vec![local.clone()]}],catalog:vec![],assets:BTreeMap::from([(h.clone(),data.clone())])};
        let count:i64=c.query_row("SELECT count(*) FROM item",[],|r|r.get(0)).unwrap();
        {
            let tx=c.transaction().unwrap();
            let result=apply(&tx,1,rows.clone(),pack(),BTreeMap::from([(0,"download")]),&storage,"test",&Progress::new()).unwrap();
            assert_eq!(result["remaining"],1);tx.commit().unwrap();
        }
        assert_eq!(listing(&c,1).unwrap().len(),1);
        {
            let tx=c.transaction().unwrap();
            let result=apply(&tx,1,rows.clone(),pack(),BTreeMap::new(),&storage,"test",&Progress::new()).unwrap();
            assert_eq!(result["completed"],1);tx.commit().unwrap();
        }
        assert_eq!(c.query_row("SELECT count(*) FROM item",[],|r|r.get::<_,i64>(0)).unwrap(),count);
        assert!(listing(&c,1).unwrap().is_empty());
        assert_eq!(c.query_row("SELECT description FROM item_file WHERE item_id=1",[],|r|r.get::<_,String>(0)).unwrap(),"Test document");
        let tx=c.transaction().unwrap();
        assert_eq!(apply(&tx,1,rows,pack(),BTreeMap::new(),&storage,"test",&Progress::new()).unwrap()["skipped"],1);tx.commit().unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM item_file WHERE item_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        std::fs::remove_dir_all(dir).unwrap();
    }

}
