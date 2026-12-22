//! Private, single-flight author journal. Capabilities are provided afresh by
//! the caller. A saved policy fingerprint never grants access.
use super::*;

pub(in super::super) const PART: u8 = 1;
pub(in super::super) const DOC: u8 = 2;
pub(in super::super) const METRIC: u8 = 4;
pub(in super::super) const SETTINGS: u8 = 8;

#[derive(Clone, Copy)]
pub(in super::super) struct Access {
    pub profile: u64,
    pub principal: u64,
    pub policy_revision: u64,
    pub rights: u8,
}

impl Access {
    fn verify(&self, profile: u64, kind: u8) -> Result<Hash> {
        check(self.profile == profile && self.principal != 0 && self.policy_revision != 0
            && matches!(kind, PART | DOC | METRIC | SETTINGS)
            && self.rights < 16 && self.rights & kind == kind, "author access changed")?;
        Ok(hash(&encode(b'a', &(profile,self.principal,self.policy_revision,self.rights))?))
    }
}

pub(in super::super) enum Request<'a> {
    Replace(report_parts::DayPart<'a>, Option<&'a str>),
    Remove(&'a str, &'a str),
    Amount(&'a RowSelection,f64,[u8;32]),
    Document(&'a str, &'a str),
    Cell(&'a str, usize, &'a str, f64),
    Settings(&'a str),
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub(in super::super) struct Preview {
    pub base: Commit,
    pub profile: u64,
    pub policy: Hash,
    pub operation: Hash,
    pub expected_root: Hash,
    pub kind: u8,
    pub subject: String,
    pub sources: [String;2],
    pub selected: Option<String>,
    pub matches: [bool;2],
    pub required: Review,
}

impl Preview {
    pub(in super::super) fn proof(&self) -> Result<Hash> { Ok(hash(&encode(b'v',self)?)) }
}

#[derive(Serialize, Deserialize)]
struct Draft {
    preview: Preview,
    intent: Intent,
    approval: Option<Hash>,
}

pub(in super::super) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE INDEX author_file_digest ON daily_report_parts(source_id,file_sha256);
         CREATE TABLE author_draft(id INTEGER PRIMARY KEY CHECK(id=1), body BLOB NOT NULL) STRICT;
         CREATE TABLE author_receipt(operation TEXT PRIMARY KEY, proof BLOB NOT NULL) STRICT;
         CREATE TRIGGER preserve_pending BEFORE UPDATE OF pending ON state
         WHEN OLD.pending IS NOT NULL AND EXISTS(SELECT 1 FROM author_draft)
         BEGIN SELECT RAISE(ABORT,'resolve confirmed operation first'); END;"
    ).map_err(err)
}

pub(in super::super) fn active(db: &Connection) -> Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM author_draft)",[],|r|r.get(0)).map_err(err)
}

fn load(db: &Connection, store: &Store, profile: u64) -> Result<Draft> {
    check(store.durable,"not a journal profile")?;
    let raw:Vec<u8> = db.query_row("SELECT body FROM author_draft WHERE id=1 AND length(body)<=?1",
        [MAX_INTENT],|r|r.get(0)).map_err(err)?;
    store.counters.borrow_mut().local_reads += raw.len() as u64;
    let draft:Draft = unseal(b'j',&raw)?;
    let p=&draft.preview;
    check(p.profile==profile && p.base.identity==store.identity && p.operation==draft.intent.id()?
        && !draft.intent.chunks.is_empty() && valid_hash(&p.expected_root),"draft binding")?;
    draft.intent.validate(&p.base)?;
    check(db.query_row("SELECT NOT EXISTS(SELECT 1 FROM author_receipt WHERE operation=?1)",
        [&p.operation],|r|r.get(0)).map_err(err)?,"operation already resolved")?;
    let journal=pending(db,store)?;
    match (&draft.approval,journal) {
        (None,None)=>(),
        (Some(proof),Some(intent)) if proof==&p.proof()? && intent.id()?==p.operation=>(),
        _=>return Err("approval and pending disagree".into()),
    }
    Ok(draft)
}

fn checked(client:&Client, access:Access) -> Result<Draft> {
    let draft=load(&client.db,&client.store,client.profile)?;
    let p=&draft.preview;
    check(access.verify(client.profile,p.kind)?==p.policy && client.local()?==p.base,
        "invalid approval scope")?;
    Ok(draft)
}

fn save(tx:&Connection,store:&Store,draft:&Draft,initial:bool) -> Result<()> {
    let body=seal(b'j',draft)?;
    check(body.len()<=MAX_INTENT,"draft limit")?;
    let sql=if initial { "INSERT INTO author_draft VALUES(1,?1)" }
        else { "UPDATE author_draft SET body=?1 WHERE id=1" };
    check(tx.execute(sql,[&body]).map_err(err)?==1,"draft lost")?;
    store.counters.borrow_mut().local_writes+=body.len() as u64;
    Ok(())
}

fn receipt(tx:&Connection,store:&Store,p:&Preview,head:&Commit,committed:bool) -> Result<()> {
    let proof=seal(b'r',&(p.proof()?,&p.base,head,committed))?;
    tx.execute("INSERT INTO author_receipt VALUES(?1,?2)",params![p.operation,proof]).map_err(err)?;
    check(tx.execute("DELETE FROM author_draft WHERE id=1",[]).map_err(err)?==1,"lost draft")?;
    store.counters.borrow_mut().local_writes+=proof.len() as u64;
    Ok(())
}

pub(in super::super) fn guard_read(db:&Connection,store:&Store,profile:u64,op:Option<&str>)->Result<()> {
    if !store.durable { return Ok(()); }
    if !active(db)? { return check(op.is_none(),"orphaned pending"); }
    let d=load(db,store,profile)?;
    check(d.approval.is_some() && Some(d.preview.operation.as_str())==op,"resume or cancel draft")
}

// Called within the same transaction as projection, marker and pending reset.
pub(in super::super) fn finish(db:&Connection,store:&Store,profile:u64,head:&Commit)->Result<()> {
    if !store.durable || !active(db)? { return Ok(()); }
    let d=load(db,store,profile)?;
    let p=&d.preview;
    let first=Commit { identity:p.base.identity,number:p.base.number.checked_add(1).ok_or("overflow")?,
        parent:Some(p.base.id()?),root:Some(p.expected_root.clone()),operation:p.operation.clone() };
    check(d.approval.is_some(),"unconfirmed draft")?;
    store.successor(&first,head)?;
    receipt(db,store,p,head,true)
}

pub(in super::super) struct RowSelection {
    base: Hash,
    profile: u64,
    day: String,
    source: String,
    ordinal: usize,
    row: Row,
}

pub(in super::super) fn read_row(client:&Client,access:Access,day:&str,source:&str,ordinal:usize)->Result<RowSelection> {
    access.verify(client.profile,PART)?;
    let tx=client.db.unchecked_transaction().map_err(err)?;
    check(client.store.durable,"wrong profile format")?;
    let base=client.local()?.id()?;
    let row=tx.query_row("SELECT organization,work,count,amount FROM daily_report_part_rows
        WHERE day=?1 AND source_id=?2 AND row_no=?3",params![day,source,ordinal],|r|Ok(Row {
            org:r.get(0)?,work:r.get(1)?,count:r.get::<_,Option<f64>>(2)?.map(f64::to_bits),
            amount:r.get::<_,Option<f64>>(3)?.map(f64::to_bits),
        })).map_err(err)?;
    client.store.counters.borrow_mut().rows_read+=1;
    Ok(RowSelection{base,profile:client.profile,day:day.into(),source:source.into(),ordinal,row})
}

fn fingerprints(client:&Client,p:&mut Preview,index:usize,h:&Header)->Result<()> {
    for (slot,source) in p.sources.iter().enumerate() {
        p.matches[slot]=client.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM daily_report_parts WHERE source_id=?1 AND file_sha256=?2)
             OR EXISTS(SELECT 1 FROM daily_report_parts WHERE source_id=?1 AND day=?3 AND content_sha256=?4)",
            params![source,h.file,h.date,h.content],|r|r.get(0)).map_err(err)?;
    }
    p.required.ambiguous=!p.matches[index] || p.matches[1-index];
    Ok(())
}

// A position is meaningful only inside the pinned base. Follow the order
// chain to the stable occurrence before editing the corresponding leaf.
fn amount(client:&Client,p:&mut Preview,q:&RowSelection,amount:f64,file:[u8;32],
    changes:&mut Vec<Change>)->Result<()> {
    check(q.profile==client.profile && q.base==p.base.id()? && amount.is_finite(),"stale row")?;
    let index=p.sources.iter().position(|s|s==&q.source).ok_or("unknown source")?;
    let prefix=address(&q.day,index as u8+1)?;
    let old=read_group(&client.db,&client.store,prefix)?;
    let (mut header,mut rows)=unpack(&old,prefix)?;
    check(header.source==q.source && header.date==q.day && file!=header.file,"wrong input digest")?;
    let (id,row)=rows.get_mut(q.ordinal).ok_or("lost row")?;
    check(row==&q.row && row.amount!=Some(amount.to_bits()),"changed or identical row")?;
    row.amount=Some(amount.to_bits());
    let leaf=prefix | VALUES | u64::from(*id/WIDTH);
    let mut expanded = join_values(prefix, &old)?;
    let Some(Item::Values(mut group)) = expanded.remove(&leaf).or_else(|| old.get(&leaf).cloned())
        else { return Err("missing row leaf".into()) };
    check(group.insert(*id,row.clone()).as_ref()==Some(&q.row),"changed data")?;
    header.file=file;
    let coverage=header.coverage.iter().map(String::as_str).collect();
    header.content=report_parts::part_content_hash(&coverage,|visit|
        rows.iter().try_for_each(|(_,r)|visit(r.view())))?;
    p.selected=Some(q.source.clone());
    p.required.replace=true;
    p.required.other=local_item(&client.db,&client.store,address(&q.day,2-index as u8)?)?.is_some();
    p.required.quality=header.issues.is_some();
    fingerprints(client,p,index,&header)?;
    // A numeric edit keeps all existing diagnostic blocks and their digest.
    if let Some(Item::Part(saved)) = old.get(&prefix) {
        header.issues = saved.issues.clone();
        header.quality_hash = saved.quality_hash.clone();
    }
    changes.push(Change(prefix,Some(Item::Part(header))));
    let mut edited = BTreeMap::from([(leaf, Item::Values(group))]);
    split_values(prefix, &mut edited)?;
    let start = prefix | (OVERFLOW + (leaf - (prefix | VALUES)) * BLOCKS);
    for k in std::iter::once(leaf).chain(start..start + BLOCKS) {
        let value = edited.remove(&k);
        if old.get(&k) != value.as_ref() { changes.push(Change(k, value)); }
    }
    let mut c=client.store.counters.borrow_mut();
    c.storage.source_rows+=1;
    c.rows_read+=rows.len();
    Ok(())
}

fn partition(client:&Client, p:&mut Preview, day_key:&str, source:&str,
    input:Option<(report_parts::DayPart<'_>,Option<&str>)>, delta:&mut Vec<Change>) -> Result<()> {
    let slot=p.sources.iter().position(|s|s==source).ok_or("unknown source")?;
    p.selected=Some(source.to_owned());
    let prefix=address(day_key,slot as u8+1)?;
    let prior=read_group(&client.db,&client.store,prefix)?;
    let other=local_item(&client.db,&client.store,address(day_key,2-slot as u8)?)?;
    p.required.other=other.is_some();
    let k=day(day_key)?;
    let day_info=local_item(&client.db,&client.store,k)?;
    let next=if let Some((part,issues))=input {
        let coverage:BTreeSet<_>=part.organizations.iter().copied().collect();
        check(coverage.len()==part.organizations.len(),"duplicate coverage")?;
        let content=report_parts::part_content_hash(&coverage, |visit|
            part.rows.iter().copied().try_for_each(visit))?;
        p.required.replace=!prior.is_empty();
        p.required.quality=issues.is_some();
        if day_info.is_none() {
            let id=client.db.query_row("SELECT 'composed-'||lower(hex(randomblob(16)))",[],|r|r.get(0)).map_err(err)?;
            delta.push(Change(k,Some(Item::Day(day_key.into(),id))));
        }
        let h=Header { date:day_key.into(),source:source.into(),file:part.file_sha256,content,
            coverage:coverage.into_iter().map(str::to_owned).collect(),issues:issues.map(str::to_owned),quality_hash:None,next:1 };
        // Repacking identical facts and quality is not a new contribution.
        // Preserve the fingerprint of the last substantive write.
        if let Some(Item::Part(previous))=prior.get(&prefix) {
            if previous.source==h.source && previous.content==h.content && unpack(&prior,prefix)?.0.issues==h.issues {
                return Err("no business changes".into());
            }
        }
        fingerprints(client,p,slot,&h)?;
        let rows:Vec<_>=part.rows.iter().map(|r|Row{org:r.organization.into(),work:r.work.into(),
            count:r.count.map(f64::to_bits),amount:r.amount.map(f64::to_bits)}).collect();
        client.store.counters.borrow_mut().storage.source_rows+=rows.len() as u64;
        match pack(prefix,h.clone(),rows.clone(),&prior,false) {
            Err(e) if e=="ambiguous row identity"=>{
                p.required.ambiguous=true;
                pack(prefix,h,rows,&prior,true)?
            }
            result=>result?,
        }
    } else {
        check(!prior.is_empty() && day_info.is_some(),"missing part")?;
        p.required.remove=true;
        if other.is_none() { delta.push(Change(k,None)); }
        BTreeMap::new()
    };
    for k in prior.keys().filter(|k|!next.contains_key(k)) { delta.push(Change(*k,None)); }
    for (k,item) in next {
        if prior.get(&k)!=Some(&item) { delta.push(Change(k,Some(item))); }
    }
    Ok(())
}

fn project(tx:&Transaction<'_>, store:&Store, base:&Commit, intent:&Intent)->Result<Hash> {
    tx.execute_batch("SAVEPOINT preview").map_err(err)?;
    let mut apply=Apply { db:tx, store, days:BTreeMap::new() };
    store.preview.set(true);
    let result=apply.walk(0,0,base.root.as_deref(),Delta::Publish(Batch::Parts(&intent.chunks)));
    store.preview.set(false);
    let root=result?;
    check(root!=base.root,"empty projection")?;
    complete(tx,store,root.as_deref())?;
    tx.execute_batch("ROLLBACK TO preview; RELEASE preview").map_err(err)?;
    root.ok_or("empty root".into())
}

pub(in super::super) fn prepare(client:&mut Client,access:Access,request:Request<'_>)->Result<Preview> {
    let store=&client.store;
    check(store.durable,"journal role required")?;
    let _lock=lock_publication(&store.folder)?;
    store.writable()?;
    let tx=Transaction::new_unchecked(&client.db,TransactionBehavior::Immediate).map_err(err)?;
    let base=client.local()?;
    check(base.number>=2 && base==store.tip()? && !active(&tx)? && pending(&tx,store)?.is_none(),
        "stale base or outstanding operation")?;
    let meta=installed_catalog(&tx,store)?;
    let (kind,id)=match &request {
        Request::Replace(part,_) => (PART,part.day),
        Request::Amount(q,_,_) => (PART,&q.day[..]),
        Request::Remove(d,_) => (PART,*d),
        Request::Document(id,_) => (DOC,*id),
        Request::Cell(id,_,_,_) => (METRIC,*id),
        Request::Settings(_) => (SETTINGS,"settings"),
    };
    let mut p=Preview { policy:access.verify(client.profile,kind)?,profile:client.profile,
        base, kind, subject:id.into(),sources:[meta.sources[0].id.clone(),meta.sources[1].id.clone()],
        operation:String::new(),expected_root:String::new(),selected:None,
        matches:[false;2],required:Review::default() };
    let mut chunks=Vec::new();
    match request {
        Request::Replace(part,issues) =>
            partition(client,&mut p,part.day,part.source_id,Some((part,issues)),&mut chunks)?,
        Request::Amount(q,v,file) => amount(client,&mut p,q,v,file,&mut chunks)?,
        Request::Remove(date,source) => partition(client,&mut p,date,source,None,&mut chunks)?,
        other => {
            p.required.replace=true;
            records::edit(client,other,&meta,&mut chunks)?;
        }
    }
    check(!chunks.is_empty(),"no business changes")?;
    if kind==METRIC {
        chunks.push(Change(5,Some(Item::MetricRevision(meta.metric_revision.checked_add(1).ok_or("metric limit")?))));
    } else {
        chunks.push(Change(0,Some(Item::Revision(meta.revision.checked_add(1).ok_or("revision limit")?))));
    }
    chunks.sort_unstable_by_key(|c|c.0);
    let intent=Intent { identity:p.base.identity,base:p.base.id()?,edits:vec![],chunks,
        nonce:tx.query_row("SELECT randomblob(16)",[],|r|r.get(0)).map_err(err)? };
    intent.validate(&p.base)?;
    p.operation=intent.id()?;
    p.expected_root=project(&tx,store,&p.base,&intent)?;
    save(&tx,store,&Draft { preview:p.clone(), intent, approval:None },true)?;
    store.stop(Fault::BeforeDraft)?;
    tx.commit().map_err(err)?;
    store.counters.borrow_mut().journal_commits+=1;
    Ok(p)
}

// The UI-facing adapter can inspect the exact before/after fragments without
// another import or regeneration. This is a local view, never put on the wire.
pub(in super::super) fn inspect(client:&Client,access:Access)->Result<(Preview,bool,Vec<u8>)> {
    let tx=client.db.unchecked_transaction().map_err(err)?;
    let d=checked(client,access)?;
    let mut diff=Vec::new();
    for Change(k,value) in &d.intent.chunks {
        diff.push((*k,local_item(&tx,&client.store,*k)?,value));
    }
    Ok((d.preview,d.approval.is_some(),encode(b'x',&diff)?))
}

pub(in super::super) fn confirm(client:&Client,access:Access,seen:&Preview,yes:Review,
    choice:Option<&str>)->Result<()> {
    let store=&client.store;
    let _lock=lock_publication(&store.folder)?;
    store.writable()?;
    let tx=Transaction::new_unchecked(&client.db,TransactionBehavior::Immediate).map_err(err)?;
    let mut d=checked(client,access)?;
    let needed=seen.required;
    check(d.approval.is_none() && &d.preview==seen && seen.base==store.tip()?
        && seen.selected.as_deref()==choice && (!needed.other || yes.other)
        && (!needed.quality || yes.quality) && (!needed.replace || yes.replace)
        && (!needed.remove || yes.remove) && (!needed.ambiguous || yes.ambiguous),
        "explicit current approval required")?;
    d.approval=Some(seen.proof()?);
    let bytes=seal(b'J',&d.intent)?;
    check(bytes.len()<=MAX_INTENT,"pending limit")?;
    save(&tx,store,&d,false)?;
    check(tx.execute("UPDATE state SET pending=?1 WHERE singleton=1 AND pending IS NULL",
        [&bytes]).map_err(err)?==1,"pending conflict")?;
    store.counters.borrow_mut().local_writes+=bytes.len() as u64;
    store.stop(Fault::BeforeConfirm)?;
    tx.commit().map_err(err)?;
    store.counters.borrow_mut().journal_commits+=1;
    store.stop(Fault::AfterIntent)
}

pub(in super::super) fn resume(client:&mut Client,access:Access,seen:&Preview)->Result<Commit> {
    let _lock=lock_publication(&client.store.folder)?;
    let d=checked(client,access)?;
    check(&d.preview==seen && d.approval.is_some(),"not this approval")?;
    if client.store.tip()?==seen.base {
        client.store.writable()?;
        client.publish(&seen.base,&d.intent)
    } else {
        client.receive(Some(&seen.operation))
    }
}

pub(in super::super) fn check_root(tx:&Connection,store:&Store,profile:u64,intent:&Intent,root:Option<&str>)->Result<()> {
    let d=load(tx,store,profile)?;
    check(d.approval.is_some() && d.preview.operation==intent.id()?
        && Some(d.preview.expected_root.as_str())==root,"different reviewed projection")
}

pub(in super::super) fn cancel(client:&Client,access:Access,seen:&Preview)->Result<()> {
    let store=&client.store;
    let _lock=lock_publication(&store.folder)?;
    let tx=Transaction::new_unchecked(&client.db,TransactionBehavior::Immediate).map_err(err)?;
    let d=checked(client,access)?;
    check(&d.preview==seen,"not the outstanding operation")?;
    let now=store.tip()?;
    check(store.successor(&seen.base,&now)?.as_ref()!=Some(&seen.operation),
        "already published, recover the receipt")?;
    if d.approval.is_some() && now==seen.base {
        let candidate=Commit{ identity:seen.base.identity,number:seen.base.number.checked_add(1).ok_or("overflow")?,
            parent:Some(seen.base.id()?),root:Some(seen.expected_root.clone()),operation:seen.operation.clone() };
        check(!store.object(b'C',&candidate.id()?)?.try_exists().map_err(err)?,
            "ambiguous commit evidence, resume exact operation")?;
    }
    receipt(&tx,store,seen,&now,false)?;
    check(tx.execute("UPDATE state SET pending=NULL WHERE singleton=1",[]).map_err(err)?==1,"lost state")?;
    tx.commit().map_err(err)?;
    store.counters.borrow_mut().journal_commits+=1;
    Ok(())
}

// Capture the one reviewed contribution before rolling back the workbook
// transaction. Nothing in this object contains the local path or file name.
pub(in super::super) struct Contribution(Header, Vec<Row>);

impl Contribution {
    pub(in super::super) fn read(db: &Connection, date: &str, source: &str) -> Result<Self> {
        let (header, rows) = read_part(db, date, source)?.ok_or("missing input")?;
        Ok(Self(header, rows))
    }

    pub(in super::super) fn prepare(&self, client: &mut Client, access: Access) -> Result<()> {
        let h = &self.0;
        let organizations: Vec<_> = h.coverage.iter().map(String::as_str).collect();
        let rows: Vec<_> = self.1.iter().map(Row::view).collect();
        let part = report_parts::DayPart { day: &h.date, source_id: &h.source, file_sha256: h.file,
            organizations: &organizations, rows: &rows };
        prepare(client, access, Request::Replace(part, h.issues.as_deref()))?;
        Ok(())
    }

    pub(in super::super) fn matches(&self, client: &Client, access: Access) -> Result<()> {
        let h = &self.0;
        let expected = reviewed_header(client, access)?;
        check(h.date == expected.date && h.source == expected.source && h.file == expected.file
            && h.content == expected.content
            && match &expected.quality_hash {
                Some(digest) => h.issues.as_ref().is_some_and(|s| hash(s.as_bytes()) == *digest),
                None => h.issues == expected.issues,
            }, "different workbook")
    }
}

fn reviewed_header(client: &Client, access: Access) -> Result<Header> {
    let d = checked(client, access)?;
    check(d.preview.kind == PART && !d.preview.required.remove, "not a part review")?;
    d.intent.chunks.into_iter().find_map(|change| match change.1 {
        Some(Item::Part(h)) => Some(h),
        _ => None,
    }).ok_or_else(|| "no reviewed contribution".into())
}

pub(in super::super) fn same_part(client: &Client, access: Access, part: &report_parts::DayPart<'_>) -> Result<()> {
    let h = reviewed_header(client, access)?;
    let coverage: BTreeSet<_> = part.organizations.iter().copied().collect();
    check(h.date == part.day && h.source == part.source_id && h.file == part.file_sha256
        && h.issues.is_none() && h.quality_hash.is_none() && coverage.len() == part.organizations.len()
        && h.content == report_parts::part_content_hash(&coverage, |visit|
            part.rows.iter().copied().try_for_each(visit))?, "different approved contribution")
}
