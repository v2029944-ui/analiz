//! Offline rehearsal only. A staged directory has no activation record.
//! Both the writer and the reader hold the same cross-process publication
//! lock for their entire access to shared objects. No lease expires on time.
use super::*;

pub(super) const ACTIVE:&str="analiz-generation-active.snapshot";
#[cfg(test)]
const BARRIER:&str="analiz-generation-cutover.snapshot";
pub(super) const FORWARD:&str="analiz-generation-forward.snapshot";

// A lost/rolled-back pointer must not unlock the old source. Conservative
// refusal also covers an interrupted first pointer replacement.
pub(super) fn protect(s:&Store)->Result<()> {
    once(s,&s.folder.join(FORWARD),&seal(b'W',&s.identity)?)
}

#[cfg(test)]
const REVERSE:&str="analiz-generation-return.snapshot";
#[cfg(test)]
const LOCK:&str=".analiz-publication.lock";

pub(super) fn store(path:&Path,id:Identity)->Result<Store> {
    let root=directory(path)?;
    let temp=directory(&std::env::temp_dir())?;
    if root==temp || !root.starts_with(&temp) {
        #[cfg(feature = "ci-webview2")]
        {
            let home=std::env::var_os("ANALIZ_SMOKE_DATA_ROOT").ok_or("missing local profile")?;
            let local=directory(Path::new(&home))?;
            let share=crate::storage::shared_runtime::diagnostic_share(local.parent().ok_or("missing stand")?)?;
            check(path==share && directory(&share)?==root,"wrong diagnostic share")?;
        }
        #[cfg(not(feature = "ci-webview2"))]
        return Err("isolated test directory required".into());
    }
    let mut s=records::store(&root,id)?;
    s.durable=true;
    Ok(s)
}

pub(super) fn enabled(s:&Store)->Result<()> {
    let initial:Commit=unseal(b'A',&s.read(&s.folder.join(ACTIVE),false)?)?;
    initial.validate(s.identity)?;
    check(initial.number==2 && initial.root.is_some() && s.commit(&initial.id()?)?==initial,
        "unverified initial state")
}

#[cfg(test)]
fn activate_locked(s:&Store,initial:&Commit)->Result<()> {
    check(initial.number==2 && initial==&s.tip()? && !s.folder.join(FREEZE).try_exists().map_err(err)?,
        "cannot activate this store")?;
    once(s,&s.folder.join(ACTIVE),&seal(b'A',initial)?)?;
    s.writable()
}

fn once(s:&Store,path:&Path,bytes:&[u8])->Result<()> {
    if path.try_exists().map_err(err)? {
        check(s.read(path,false)?==bytes,"different transition")
    } else {
        s.write(path,bytes,false,false)
    }
}

pub(super) fn digest(path:&Path)->Result<Hash> {
    let mut h=Sha256::new();
    std::io::copy(&mut open_regular(path)?,&mut h).map_err(err)?;
    Ok(format!("{:x}",h.finalize()))
}

// A private, write-once backup. The opaque numbered files are not a second
// legacy generation namespace. Both copies are re-read before any switch.
#[cfg(test)]
fn archive(old:&Path,vault:&Path,copy:bool)->Result<BTreeMap<String,Hash>> {
    let state=checkpoint::read(old)?.ok_or("unregistered source")?;
    check(!state.has_pin(),"legacy publication in flight")?;
    let mut names=BTreeSet::new();
    for entry in fs::read_dir(old).map_err(err)? {
        let entry=entry.map_err(err)?;
        let name=entry.file_name().into_string().map_err(|_|"unsupported file")?;
        if name==BARRIER || name==LOCK { continue; }
        check(entry.file_type().map_err(err)?.is_file(),"unexpected legacy object")?;
        names.insert(name);
    }
    let mut proof=BTreeMap::new();
    for (i,name) in names.into_iter().enumerate() {
        let src=old.join(&name);
        let target=vault.join(format!("backup-{i}"));
        if copy {
            let mut f=OpenOptions::new().write(true).create_new(true).open(&target).map_err(err)?;
            std::io::copy(&mut open_regular(&src)?,&mut f).map_err(err)?;
            f.sync_all().map_err(err)?;
        }
        let id=digest(&src)?;
        check(id==digest(&target)?,"legacy backup mismatch")?;
        proof.insert(name,id);
    }
    if copy { files::sync_directory(vault)?; }
    Ok(proof)
}

// Multiplicity, SQLite types and exact REAL bit patterns. Only the documented
// local fields are excluded. This verification is never run on a normal edit.
pub(super) fn business(db:&Connection,legacy:bool)->Result<Hash> {
    business_with_progress(db, legacy, None)
}

pub(super) fn business_with_progress(db: &Connection, legacy: bool,
                                    progress: Option<&dyn Fn(usize, usize)>) -> Result<Hash> {
    use rusqlite::types::ValueRef;
    records::schema(db)?;
    report_parts_snapshot::validate_parts(db)?;
    check(db.query_row("SELECT NOT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",[],|r|r.get(0))
        .map_err(err)?,"broken dependencies")?;
    let mut h=Sha256::new();
    let total = wire::TABLES.len() + report_parts_snapshot::PART_TABLES.len();
    if let Some(notify) = progress { notify(0, total); }
    for (index, &(table,fields)) in wire::TABLES.iter().chain(report_parts_snapshot::PART_TABLES).enumerate() {
        let cols=match table {
            "reports"=>"id,report_type,period_start,period_end,source_name,json_remove(CAST(json AS TEXT),'$.desktopFolder','$.desktopSource','$.fileName')",
            "kv"=>"name,json(CAST(json AS TEXT))",
            _=>fields,
        };
        let filter=if table=="kv" { "WHERE name='settings'" } else { "" };
        let mut stmt=db.prepare(&format!("SELECT {cols} FROM {table} {filter}")).map_err(err)?;
        let n=stmt.column_count();
        let mut cursor=stmt.query([]).map_err(err)?;
        let mut hashes=Vec::new();
        while let Some(row)=cursor.next().map_err(err)? {
            let mut row_hash=Sha256::new();
            for i in 0..n {
                let raw=row.get_ref(i).map_err(err)?;
                match raw {
                    ValueRef::Null=>row_hash.update([0]),
                    ValueRef::Integer(v)=>{ row_hash.update([1]);row_hash.update(v.to_be_bytes()); }
                    ValueRef::Real(v)=>{ row_hash.update([2]);row_hash.update(v.to_bits().to_be_bytes()); }
                    ValueRef::Text(v) if i==4 && legacy && matches!(table,"reports"|"metric_report_docs")=>{
                        row_hash.update([3]);
                        row_hash.update(Sha256::digest(records::source(std::str::from_utf8(v).map_err(err)?)?.as_bytes()));
                    }
                    ValueRef::Text(v)=>{ row_hash.update([3]);row_hash.update(Sha256::digest(v)); }
                    ValueRef::Blob(v)=>{ row_hash.update([4]);row_hash.update(Sha256::digest(v)); }
                }
            }
            hashes.push(row_hash.finalize());
        }
        hashes.sort_unstable();
        h.update(table.as_bytes());
        h.update((hashes.len() as u64).to_be_bytes());
        for row in hashes { h.update(row); }
        if let Some(notify) = progress { notify(index + 1, total); }
    }
    Ok(format!("{:x}",h.finalize()))
}

#[cfg(test)]
fn independent(s:&Store,cache:&Path,expected:&Commit,proof:&str)->Result<()> {
    let tmp=tempfile::tempdir_in(cache).map_err(err)?;
    let (storage,mut r)=parts::open(store(&s.folder,s.identity)?,87,tmp.path(),true)?;
    // Caller holds the publication lease. Rebuild from the shared objects.
    check(r.receive(None)?==*expected && business(&r.db,false)?==proof
        && storage.revision()?==crate::storage::read_model::revision(&r.db)?,
        "independent readback mismatch")
}

#[cfg(test)]
fn seed(w:&mut Client,plan:&Intent)->Result<Commit> {
    w.store.bootstrap=Some(plan.id()?);
    let result=w.submit(plan);
    w.store.bootstrap=None;
    result
}

#[derive(Serialize,Deserialize,Debug,PartialEq,Eq)]
#[cfg(test)]
pub(super) struct Plan {
    old:PathBuf,
    new:PathBuf,
    vault:PathBuf,
    cache:PathBuf,
    legacy:u64,
    archive:Hash,
    business:Hash,
    pub initial:Commit,
}

#[cfg(test)]
pub(super) fn stage(old:&Path,new:&Path,vault:&Path,cache:&Path,id:Identity)->Result<Plan> {
    let old=directory(old)?;
    let new=directory(new)?;
    let vault=directory(vault)?;
    let cache=directory(cache)?;
    let dirs=[&old,&new,&vault,&cache];
    let temp=directory(&std::env::temp_dir())?;
    check(dirs.iter().all(|p|**p!=temp && p.starts_with(&temp)),"isolated rehearsal only")?;
    for (i,a) in dirs.iter().enumerate() {
        for b in &dirs[i+1..] { separate(a,b)?; }
    }
    check(id.epoch>1 && fs::read_dir(&vault).map_err(err)?.next().is_none(),"fresh private vault required")?;
    let _old_lock=lock_publication(&old)?;
    let (legacy,parts)=head_with_format(&old)?;
    check(legacy>0 && parts,"unsupported source")?;
    let archive=hash(&encode(b'b',&archive(&old,&vault,true)?)?);
    let input=Checkout::open(&old,&cache)?;
    let db=input.storage.connect()?;
    let proof=business(&db,true)?;
    let temp=tempfile::tempdir_in(&cache).map_err(err)?;
    let (_,mut w)=parts::open(store(&new,id)?.initialize()?,86,temp.path(),true)?;
    w.sync()?;
    let source=parts::Input::start(db,&w)?;
    let intent=source.plan(&w,parts::Review::default())?.ok_or("empty migration")?;
    let initial=seed(&mut w,&intent)?;
    let _new_lock=lock_publication(&new)?;
    independent(&w.store,&cache,&initial,&proof)?;
    let plan=Plan{old,new,vault,cache,legacy,archive,business:proof,initial};
    w.store.write(&plan.vault.join("plan"),&seal(b'm',&plan)?,false,false)?;
    Ok(plan)
}

#[derive(Clone,Copy,PartialEq)]
#[cfg(test)]
pub(super) enum Stop { None, Fenced, Activated, Frozen, Verified, Reserved }

#[cfg(test)]
fn pause(actual:Stop,point:Stop)->Result<()> { check(actual!=point,"interrupted cutover") }

#[cfg(test)]
impl Plan {
    pub(super) fn reopen(vault:&Path)->Result<Self> {
        let root=directory(vault)?;
        let mut bytes=Vec::new();
        open_regular(&root.join("plan"))?.take(LIMIT as u64+1).read_to_end(&mut bytes).map_err(err)?;
        let plan:Self=unseal(b'm',&bytes)?;
        check(plan.vault==root && directory(&plan.old)?==plan.old && directory(&plan.new)?==plan.new,
            "relocated cutover")?;
        Ok(plan)
    }

    fn verify(&self,s:&Store,cache:&Path)->Result<Vec<u8>> {
        check(directory(cache)?==self.cache,"wrong verification profile")?;
        check(Self::reopen(&self.vault)?==*self && self.initial.identity==s.identity &&
            self.new==s.folder,"foreign plan")?;
        check(hash(&encode(b'b',&archive(&self.old,&self.vault,false)?)?)==self.archive,
            "old store changed")?;
        seal(b'f',&self.initial)
    }

    pub(super) fn cutover(&self,cache:&Path,stop:Stop)->Result<()> {
        let s=store(&self.new,self.initial.identity)?;
        let _legacy=lock_publication(&self.old)?;
        let _new=lock_publication(&self.new)?;
        let fence=self.verify(&s,cache)?;
        check(s.tip()?==self.initial && !s.folder.join(FREEZE).try_exists().map_err(err)?,"stale migration")?;
        let barrier=self.old.join(BARRIER);
        if !barrier.try_exists().map_err(err)? {
            check(head(&self.old)?==self.legacy,"stale legacy")?;
        }
        independent(&s,cache,&self.initial,&self.business)?;
        once(&s,&barrier,&fence)?;
        check(head(&self.old).is_err(),"legacy still active")?;
        pause(stop,Stop::Fenced)?;
        activate_locked(&s,&self.initial)?;
        pause(stop,Stop::Activated)
    }

    pub(super) fn rollback(&self,cache:&Path,stop:Stop)->Result<()> {
        let s=store(&self.new,self.initial.identity)?;
        let _legacy=lock_publication(&self.old)?;
        let _new=lock_publication(&self.new)?;
        let fence=self.verify(&s,cache)?;
        let barrier=self.old.join(BARRIER);
        check(!self.new.join(FORWARD).try_exists().map_err(err)? && s.tip()?==self.initial && s.read(&barrier,false)?==fence,"requires reverse transfer")?;
        once(&s,&self.new.join(FREEZE),&seal(b'F',&self.initial.id()?)?)?;
        pause(stop,Stop::Frozen)?;
        independent(&s,cache,&self.initial,&self.business)?;
        fs::remove_file(barrier).map_err(err)?;
        files::sync_directory(&self.old)?;
        check(head(&self.old)?==self.legacy,"legacy readback")
    }

    // The legacy format has no epoch fence. A post-write return point must
    // therefore be a fresh epoch, never an unlock of the obsolete source.
    pub(super) fn reverse(&self,expected:&Commit,target:&Path,cache:&Path,stop:Stop)->Result<Commit> {
        let s=store(&self.new,self.initial.identity)?;
        let target=directory(target)?;
        let cache=directory(cache)?;
        for dir in [&self.old,&self.new,&self.vault,&cache] { separate(dir,&target)?; }
        let _legacy=lock_publication(&self.old)?;
        let _current=lock_publication(&self.new)?;
        let fence=self.verify(&s,&cache)?;
        check(s.read(&self.old.join(BARRIER),false)?==fence,"legacy fence lost")?;
        enabled(&s)?;
        check(s.tip()?==*expected && expected.number>self.initial.number,"unexpected reverse base")?;
        s.successor(&self.initial,expected)?;
        once(&s,&s.folder.join(FREEZE),&seal(b'F',&expected.id()?)?)?;
        pause(stop,Stop::Frozen)?;
        let id=Identity{database:s.identity.database,epoch:s.identity.epoch.checked_add(1).ok_or("epoch limit")?};
        let private=self.vault.join("return-plan");
        let current=tempfile::tempdir_in(&cache).map_err(err)?;
        let (_,mut reader)=parts::open(store(&self.new,s.identity)?,88,current.path(),true)?;
        check(reader.receive(None)?==*expected,"reverse input changed")?;
        let proof=business(&reader.db,false)?;
        let next=if private.try_exists().map_err(err)? {
            let (dir,from,head):(PathBuf,Commit,Commit)=unseal(b'z',&s.read(&private,false)?)?;
            check(dir==target && from==*expected,"different return already reserved")?;
            head
        } else {
            let temp=tempfile::tempdir_in(&cache).map_err(err)?;
            let (_,mut writer)=parts::open(store(&target,id)?.initialize()?,89,temp.path(),true)?;
            let base=writer.sync()?;
            let intent=parts::reverse_plan(&reader.db,&base)?;
            let next=seed(&mut writer,&intent)?;
            check(next.root==expected.root,"reverse content changed")?;
            s.write(&private,&seal(b'z',&(&target,expected,&next))?,false,false)?;
            next
        };
        let dest=store(&target,id)?;
        let _destination=lock_publication(&target)?;
        check(next.identity==id && next.root==expected.root,"reverse identity")?;
        independent(&dest,&cache,&next,&proof)?;
        pause(stop,Stop::Verified)?;
        once(&s,&self.new.join(REVERSE),&seal(b'Z',&(expected,&next))?)?;
        pause(stop,Stop::Reserved)?;
        activate_locked(&dest,&next)?;
        pause(stop,Stop::Activated)?;
        Ok(next)
    }
}
