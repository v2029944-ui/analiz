//! Complete A/B records, including shared settings and dependent documents.
use super::*;
use crate::storage::{analytics, management, metric_reports, read_model, ManagementJob};
use serde_json::Value;

pub(in super::super) fn store(folder: &Path, id: Identity) -> Result<Store> {
    let mut s = super::store(folder, id)?;
    s.records = true;
    Ok(s)
}

#[derive(Default, Debug, PartialEq, Serialize, Deserialize)]
pub(in super::super) struct Costs {
    pub selected: usize,
    pub selected_rows: usize,
    pub body_bytes: usize,
    pub reports: usize,
    pub rows: usize,
    pub json_bytes: usize,
    pub index_changes: u64,
    pub metric_docs: usize,
    pub metric_cells: usize,
    pub settings: usize,
    pub links: usize,
    pub receipts: usize,
}

impl Costs {
    pub(in super::super) fn empty(&self) -> bool { self == &Self::default() }
}

pub(in super::super) fn schema(db:&Connection) -> Result<()> {
    for &(name,fields) in wire::TABLES.iter().chain(report_parts_snapshot::PART_TABLES) {
        let actual:String=db.query_row("SELECT group_concat(name,',') FROM (
            SELECT name FROM pragma_table_xinfo(?1) ORDER BY cid)",[name],|r|r.get(0)).map_err(err)?;
        check(actual==fields,"unexpected source columns")?;
    }
    check(wire::TABLES == [
        ("reports","id,report_type,period_start,period_end,source_name,json"),
        ("kv","name,json"),
        ("report_source_diagnostic_links","report_id,anchor_id"),
        ("metric_report_docs","id,kind,start,end,source_name,row_count"),
        ("metric_report_values","report_id,row_no,organization,dimension,metric,value"),
        ("import_receipts","operation_id,revision,reports,rows,replaced"),
        ("import_generation","singleton,generation"),
        ("metric_catalog_revision","singleton,revision"),
        ("storage_revision","singleton,revision"),
    ], "unmapped shared column")
}

// The existing date space ends below 2^59. Four bits select the collection,
// 40 bits bucket the owner and 20 address fragments. Full owner IDs are
// compared before reusing a bucket. A collision is a refusal, never an alias.
pub(super) const BASE: u64 = 1 << 60;
pub(super) const SPAN: u64 = 1 << 20;
const REPORT:u64 = 1;
const METRIC:u64 = 2;
const SETTINGS:u64 = 3;
const LINK:u64 = 4;
const RECEIPT:u64 = 5;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum Fragment {
    Head(String, Hash, u32, u32),
    Block(u32, String),
}

#[derive(Debug, Serialize, Deserialize)]
struct MetricRow(Option<String>, String, BTreeMap<String,u64>);

#[derive(Debug, Serialize, Deserialize)]
enum Body {
    Report(String, String, String, Option<String>, String),
    Metric(String, String, String, String, Vec<MetricRow>),
    Settings(String),
    Link(String, Hash),
    Receipt(i64, i64, i64, i64),
}

fn prefix(kind:u64, id:&str) -> Result<u64> {
    check((REPORT..=RECEIPT).contains(&kind), "unknown record kind")?;
    label(id)?;
    let n = u64::from_str_radix(&hash(id.as_bytes())[..10],16).map_err(err)?;
    Ok(kind * BASE + n * SPAN)
}

pub(super) fn check_leaf(k:u64, item:&Item) -> Result<()> {
    let ok = match item {
        Item::Record(Fragment::Head(id,digest,first,n)) =>
            prefix(k/BASE,id)?==k && valid_hash(digest) && *n>0 && u64::from(*n)<SPAN
                && *first>0 && u64::from(*first)<SPAN,
        Item::Record(Fragment::Block(next,data)) => (REPORT..=RECEIPT).contains(&(k/BASE))
            && k%SPAN!=0 && u64::from(*next)<SPAN && (1..=16384).contains(&data.len()),
        _ => false,
    };
    check(ok,"bad record fragment")
}

// Content-defined boundaries recover after insertions. Reuse old positions
// by exact chunk and occurrence, including identical blocks. The head contains
// a digest and a single pointer, never a growing vector of child addresses.
fn split(s:&str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut rolling = 0u64;
    for (i,b) in s.bytes().enumerate() {
        rolling = rolling.wrapping_shl(1).wrapping_add(
            (u64::from(b)+1).wrapping_mul(0x9e3779b185ebca87).rotate_left(b as u32 % 61));
        let len = i+1-start;
        if len>=2048 && (rolling & 4095 == 0 || len>=16381) && s.is_char_boundary(i+1) {
            parts.push(&s[start..=i]);
            start=i+1;
        }
    }
    if start<s.len() { parts.push(&s[start..]); }
    parts
}

type Pages = BTreeMap<u64,Item>;

fn pack(base:u64, id:&str, s:&str, old:&Pages) -> Result<Pages> {
    let mut reusable = BTreeMap::<&str,VecDeque<u32>>::new();
    for (&k,item) in old {
        if let Item::Record(Fragment::Block(_,bytes))=item {
            reusable.entry(bytes).or_default().push_back((k-base) as u32);
        }
    }
    let parts=split(s);
    check(!parts.is_empty() && parts.len()<SPAN as usize,"record too large")?;
    let mut slots:Vec<u32>=parts.iter().map(|p| reusable.get_mut(p)
        .and_then(VecDeque::pop_front).unwrap_or(0)).collect();
    let used:BTreeSet<_>=slots.iter().copied().collect();
    let mut free=(1..SPAN as u32).filter(|k| !used.contains(k));
    for k in &mut slots {
        if *k==0 { *k=free.next().ok_or("fragment slots exhausted")?; }
    }
    let mut out=BTreeMap::new();
    out.insert(base,Item::Record(Fragment::Head(id.into(),hash(s.as_bytes()),slots[0],slots.len() as u32)));
    for (index,p) in parts.into_iter().enumerate() {
        let next=slots.get(index+1).copied().unwrap_or(0);
        out.insert(base+u64::from(slots[index]),Item::Record(Fragment::Block(next,p.into())));
    }
    Ok(out)
}

fn unpack(base:u64,pages:&Pages) -> Result<(String,Body)> {
    let Some(Item::Record(Fragment::Head(id,digest,first,n)))=pages.get(&base) else {
        return Err("record head missing".into());
    };
    check(pages.len()==*n as usize+1,"unreachable record block")?;
    let mut data=String::new();
    let mut k=*first;
    let mut seen=BTreeSet::new();
    while k!=0 {
        check(seen.insert(k),"cycle in record")?;
        let Some(Item::Record(Fragment::Block(next,chunk)))=pages.get(&(base+u64::from(k))) else {
            return Err("missing block".into());
        };
        check(data.len()+chunk.len()<=MAX_INTENT,"record too large")?;
        data.push_str(chunk);
        k=*next;
    }
    check(seen.len()==*n as usize && hash(data.as_bytes())==*digest,"record hash or length mismatch")?;
    let body:Body=serde_json::from_str(&data).map_err(err)?;
    check(serde_json::to_string(&body).map_err(err)?==data,"noncanonical record")?;
    Ok((id.clone(),body))
}

pub(super) fn initialize(tx:&Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE v2_valid(singleton INTEGER PRIMARY KEY CHECK(singleton=1),dirty INTEGER NOT NULL) STRICT;
        INSERT INTO v2_valid VALUES(1,0);
        CREATE TABLE v2_owners(bucket INTEGER PRIMARY KEY,id TEXT NOT NULL) STRICT;
        CREATE TABLE v2_link_hash(report_id TEXT PRIMARY KEY,digest TEXT NOT NULL) STRICT;").map_err(err)?;
    // These tables are not protected by the ordinary Storage revision.
    for table in ["metric_report_docs","metric_report_values","metric_catalog_revision",
        "report_source_diagnostic_links","import_receipts","import_generation","v2_link_hash",
        "report_rows","report_row_index","analysis_reports","analysis_orgs","management_report_meta",
        "v2_owners","v2_chunks","report_data_sources","composed_report_days","daily_report_parts",
        "daily_report_part_rows","daily_report_part_quality","daily_report_part_organizations"] {
        for action in ["INSERT","UPDATE","DELETE"] {
            tx.execute_batch(&format!("CREATE TRIGGER changed_{table}_{action} AFTER {action} ON {table}
                WHEN (SELECT dirty FROM v2_valid WHERE singleton=1)=0
                BEGIN UPDATE v2_valid SET dirty=1; END;")).map_err(err)?;
        }
    }
    Ok(())
}

pub(in super::super) fn check_base(db:&Connection) -> Result<()> {
    check(db.query_row("SELECT dirty=0 FROM v2_valid WHERE singleton=1",[],|r|r.get(0)).map_err(err)?,
        "uncommitted record changes")
}

pub(in super::super) fn seal_base(db:&Connection) -> Result<()> {
    db.execute("UPDATE v2_valid SET dirty=0 WHERE dirty=1",[]).map_err(err)?;
    check_base(db)
}

pub(super) fn touch(db:&Connection,k:u64,prior:Option<&[u8]>) -> Result<u64> {
    let base=k-k%SPAN;
    if k==base {
        if let Some(bytes)=prior {
            let (_,item):(u64,Item)=decode(b'P',bytes)?;
            let Item::Record(Fragment::Head(id,..))=item else { return Err("missing old owner".into()); };
            check(owner(db,base)?.as_ref()==Some(&id),"wrong old owner")?;
        }
    }
    Ok(base)
}

fn owner(db:&Connection,base:u64) -> Result<Option<String>> {
    db.query_row("SELECT id FROM v2_owners WHERE bucket=?1",[base],|r|r.get(0)).optional().map_err(err)
}

pub(super) fn watch_composed(db:&Connection, scope:&str) -> Result<()> {
    for (action,row) in [("INSERT","new"),("DELETE","old"),("UPDATE","old"),("UPDATE","new")] {
        db.execute_batch(&format!("CREATE {scope} TRIGGER composed_{action}_{row} AFTER {action} ON main.reports
            WHEN EXISTS(SELECT 1 FROM composed_report_days WHERE report_id={row}.id)
            BEGIN INSERT INTO edits VALUES({row}.period_start,'') ON CONFLICT DO NOTHING; END;")).map_err(err)?;
    }
    Ok(())
}

pub(super) fn track(db:&Connection, initial:bool, scope:&str) -> Result<()> {
    db.execute_batch(&format!("CREATE {scope} TABLE record_edits(kind INTEGER,id TEXT,PRIMARY KEY(kind,id)) WITHOUT ROWID;")).map_err(err)?;
    for (kind,table,column) in [
        (REPORT,"reports","id"),(METRIC,"metric_report_docs","id"),
        (METRIC,"metric_report_values","report_id"),(SETTINGS,"kv","name"),
        (LINK,"report_source_diagnostic_links","report_id"),(RECEIPT,"import_receipts","operation_id"),
    ] {
        let filter = |row:&str| match kind {
            REPORT=>format!("NOT EXISTS(SELECT 1 FROM composed_report_days WHERE report_id={row}.id)"),
            SETTINGS=>format!("{row}.name='settings'"),
            _=>"1".into(),
        };
        if initial { db.execute_batch(&format!("INSERT OR IGNORE INTO record_edits
            SELECT {kind},v.{column} FROM main.{table} v WHERE {};",filter("v"))).map_err(err)?; }
        for (action,row) in [("INSERT","new"),("DELETE","old"),("UPDATE","old"),("UPDATE","new")] {
            db.execute_batch(&format!("CREATE {scope} TRIGGER track_{table}_{action}_{row} AFTER {action} ON main.{table}
                WHEN {} BEGIN INSERT INTO record_edits VALUES({kind},{row}.{column}) ON CONFLICT DO NOTHING; END;",
                filter(row))).map_err(err)?;
        }
    }
    Ok(())
}

fn only(v:&Value, fields:&str) -> Result<()> {
    let map=v.as_object().ok_or("object required")?;
    check(map.keys().all(|key| fields.split_ascii_whitespace().any(|f|f==key)), "unknown field")
}

fn label(s:&str) -> Result<()> {
    // IDs, filenames and untyped fields are not display names.
    check(!s.contains('/') && !matches!(s.trim(), "." | ".."), "private value")?;
    business_label(s)
}

fn work_label(s: &str) -> Result<()> {
    stored_work(s, business_label)
}

fn business_label(s:&str) -> Result<()> {
    safe_text(s)?;
    // Only typed labels: punctuation is data, not a path separator. Preserve
    // the exact text (including trailing or repeated slashes). Reject roots
    // and relative path components even with whitespace around them.
    if s.contains('/') {
        check(!s.trim_start().starts_with('/')
            && !s.split('/').any(|part| matches!(part.trim(), "." | "..")),
            "invalid business label")?;
    }
    let lower=s.to_lowercase();
    check(!["password","bearer","token","secret=",".json",".zip",".txt",".db",".sqlite","api_key"]
        .iter().any(|p|lower.contains(p)), "private value")
}

pub(in super::super) fn source(s:&str) -> Result<String> {
    check(!s.contains(['\\','/']) && !s.contains(':') && !s.is_empty(),"local source path")?;
    if [".xlsx",".xls",".xlsm",".csv",".json",".pdf",".xlsb"].iter().any(|x|s.to_lowercase().ends_with(x)) {
        return Ok(format!("ref-{}",hash(s.as_bytes())));
    }
    label(s)?;
    if let Some(digest) = s.strip_prefix("ref-") {
        check(valid_hash(digest), "reserved source alias")?;
    }
    Ok(s.to_owned())
}

fn check_strings(v:&Value) -> Result<()> {
    match v {
        Value::String(s) if !s.is_empty()=>label(s),
        Value::Array(list)=>list.iter().try_for_each(check_strings),
        Value::Object(m)=>m.iter().try_for_each(|(key,value)| match (key.as_str(),value) {
            // The parser records a package member here, never a filesystem path.
            ("sourceSheet", Value::String(s)) if s.strip_prefix("xl/worksheets/sheet")
                .and_then(|part| part.strip_suffix(".xml"))
                .is_some_and(|n| n.parse::<u32>().is_ok_and(|i| i != 0 && i.to_string() == n)) => Ok(()),
            ("work", Value::String(s)) if !s.is_empty() => work_label(s),
            ("organization" | "name", Value::String(s)) if !s.is_empty() => business_label(s),
            ("works" | "orgNames" | "organizations", Value::Array(values)) =>
                values.iter().try_for_each(|item| match item {
                    Value::String(s) if !s.is_empty() && key == "works" => work_label(s),
                    Value::String(s) if !s.is_empty() => business_label(s),
                    other => check_strings(other),
                }),
            _ => check_strings(value),
        }),
        _=>Ok(()),
    }
}

fn unique(db:&Connection,raw:&str) -> Result<()> {
    let dup:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM json_tree(?1)
        WHERE typeof(key)='text' GROUP BY parent,key HAVING count(*)>1)",[raw],|r|r.get(0)).map_err(err)?;
    check(!dup,"duplicate JSON field")
}

// Validation never serializes a parsed floating point value back to JSON.
// The wire retains the original decimal lexemes after removal of local names.
fn validate_report(db:&Connection,id:&str,kind:&str,start:&str,end:&str,raw:&str) -> Result<usize> {
    unique(db,raw)?;
    let v:Value=serde_json::from_str(raw).map_err(err)?;
    only(&v,"id type start end rows organizations count amount hasMismatch warnings rowCount \
        sourceImportMode sourceHash sourceSheet sheetName sourceMapping sourceReportId sourceFormat \
        sourceBlock sourceCoverage sourceControlDate explicitZero sourceCol sourceCountCol sourceAmountCol \
        sourceDiagnosticsReport sourceDiagnostics sourceIssues organizationTotals issues totals issueCount controlCount")?;
    check(v["id"]==id && v["type"]==kind && v["start"]==start && v["end"]==end
        && valid_date(start) && valid_date(end) && matches!(kind,"day"|"week"|"month"),"bad report metadata")?;
    let rows=v["rows"].as_array().ok_or("missing rows")?;
    check(v.get("rowCount").is_none_or(|n|n.as_u64()==Some(rows.len() as u64)), "wrong row count")?;
    for row in rows {
        only(row,"row_index organization work count amount source_row work_cell count_cell amount_cell")?;
        work_label(row["work"].as_str().ok_or("missing label")?)?;
        business_label(row["organization"].as_str().ok_or("missing label")?)?;
        for key in ["count","amount"] {
            check(row.get(key).is_some_and(|x|x.is_null() || x.as_f64().is_some_and(f64::is_finite)), "bad numeric field")?;
        }
        check(!row["count"].is_null() || !row["amount"].is_null(),"missing values")?;
        check(row.as_object().unwrap().values().all(|v|!v.is_object() && !v.is_array()),"nested row field")?;
    }
    for (field,allowed) in [
        ("sourceMapping","header_row work_col count_col amount_col"),
        ("sourceCoverage","start end"),("sourceDiagnostics","issues relevant deferred sha256"),
    ] {
        if let Some(val)=v.get(field) {
            only(val,allowed)?;
            check(val.as_object().unwrap().values().all(|x|!x.is_array() && !x.is_object()),"nested metadata")?;
        }
    }
    for (field,allowed) in [
        ("organizationTotals","organization count amount"),
        ("totals","type row name sequence kind source_row organization count amount work_cell count_cell amount_cell"),
        ("issues","type row cells expected actual scope date source_issue_sequence skipped sequence kind reason source_row organization work_cell count_cell amount_cell expected_count expected_amount actual_count actual_amount"),
        ("sourceIssues","type row cells expected actual scope date source_issue_sequence skipped sequence kind reason source_row organization work_cell count_cell amount_cell expected_count expected_amount actual_count actual_amount sheet report_id relevant"),
    ] {
        if let Some(list)=v.get(field) {
            for object in list.as_array().ok_or("diagnostic array")? {
                only(object,allowed)?;
                for (k,val) in object.as_object().unwrap() {
                    if val.is_object() {
                        check(matches!(k.as_str(),"expected"|"actual"),"unexpected object")?;
                        only(val,"count amount")?;
                        check(val.as_object().unwrap().values().all(|x|x.is_null()||x.is_number()),"bad comparison")?;
                    } else if let Some(a)=val.as_array() {
                        check(k=="cells" && a.iter().all(Value::is_string),"unexpected array")?;
                    }
                }
            }
        }
    }
    for (k,val) in v.as_object().unwrap() {
        match k.as_str() {
            "rows"|"organizationTotals"|"issues"|"totals"|"sourceIssues"|"sourceMapping"|"sourceCoverage"|"sourceDiagnostics"=>(),
            "organizations"|"warnings"=>check(val.is_null() || val.as_array().is_some_and(|a|a.iter().all(Value::is_string)),"bad strings")?,
            _=>check(!val.is_object() && !val.is_array(),"unexpected compound")?,
        }
    }
    if v.get("sourceIssues").is_some() {
        check(v.get("sourceDiagnostics").is_some(),"diagnostics without owner")?;
    }
    if let Some(d)=v.get("sourceDiagnostics") {
        check(v["sourceDiagnosticsReport"]==id && d["sha256"].as_str().is_some_and(valid_hash),"orphan diagnostics")?;
    }
    if let Some(s)=v.get("sourceHash") {
        check(s.as_str().is_some_and(valid_hash),"bad source hash")?;
    }
    for key in ["amount","count"] {
        if let Some(x)=v.get(key) {
            check(x.is_null() || x.is_number(),"bad summary type")?;
        }
    }
    for (field,list) in [("issueCount","issues"),("controlCount","totals")] {
        if let Some(x)=v.get(field) {
            check(x.as_u64()==Some(v[list].as_array().ok_or("missing controls")?.len() as u64),"bad controls")?;
        }
    }
    check_strings(&v)?;
    Ok(rows.len())
}

pub(super) fn core_settings(raw:Option<String>) -> Result<Option<String>> {
    raw.map(|s| {
        let v:Value=serde_json::from_str(&s).map_err(err)?;
        only(&v,"orgNames groups catalog workGroupTreeParents")?;
        check_strings(&v)?;
        for g in v["groups"].as_array().ok_or("missing groups")? {
            only(g,"id name works")?;
            label(g["id"].as_str().ok_or("group id")?)?;
            business_label(g["name"].as_str().ok_or("group name")?)?;
            for w in g["works"].as_array().ok_or("missing works")? { work_label(w.as_str().ok_or("work")?)?; }
        }
        for entry in v["catalog"].as_array().ok_or("missing catalog")? {
            only(entry,"work organization")?;
            work_label(entry["work"].as_str().ok_or("bad work")?)?;
            if let Some(o)=entry.get("organization") { business_label(o.as_str().ok_or("organization")?)?; }
        }
        if let Some(links)=v.get("workGroupTreeParents") {
            for l in links.as_array().ok_or("group parents")? {
                only(l,"child parent")?;
                label(l["child"].as_str().ok_or("group child")?)?;
                label(l["parent"].as_str().ok_or("group parent")?)?;
            }
        }
        Ok(serde_json::json!({"orgNames":v["orgNames"],"groups":[],"catalog":[]}).to_string())
    }).transpose()
}

fn metric(db:&Connection,id:&str) -> Result<Option<Body>> {
    let doc:Option<(String,String,String,String,usize)>=db.query_row(
        "SELECT kind,start,end,source_name,row_count FROM metric_report_docs WHERE id=?1",[id],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(err)?;
    let mut q=db.prepare("SELECT row_no,organization,dimension,metric,value FROM metric_report_values
        WHERE report_id=?1 ORDER BY row_no,metric").map_err(err)?;
    let mut values=q.query([id]).map_err(err)?;
    let mut rows:Vec<MetricRow>=Vec::new();
    while let Some(r)=values.next().map_err(err)? {
        let i:usize=r.get(0).map_err(err)?;
        let org:Option<String>=r.get(1).map_err(err)?;
        let dimension:String=r.get(2).map_err(err)?;
        let name:String=r.get(3).map_err(err)?;
        let value:f64=r.get(4).map_err(err)?;
        if rows.len()==i { rows.push(MetricRow(org.clone(),dimension.clone(),BTreeMap::new())); }
        let row=rows.get_mut(i).ok_or("non-contiguous metric")?;
        check(row.0==org && row.1==dimension && row.2.insert(name,value.to_bits()).is_none(),"ambiguous metric row")?;
    }
    if let Some((kind,start,end,s,n))=doc {
        check(rows.len()==n,"wrong metric row count")?;
        Ok(Some(Body::Metric(kind,start,end,source(&s)?,rows)))
    } else {
        check(rows.is_empty(),"orphan metric")?;
        Ok(None)
    }
}

fn report(db:&Connection,id:&str) -> Result<Option<Body>> {
    let doc:Option<(String,String,String,Option<String>,String)>=db.query_row(
        "SELECT report_type,period_start,period_end,source_name,CAST(json AS TEXT) FROM reports r
        WHERE r.id=?1 AND NOT EXISTS(SELECT 1 FROM composed_report_days WHERE report_id=r.id)",[id],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(err)?;
    let Some((kind,start,end,name,raw))=doc else {return Ok(None)};
    unique(db,&raw)?;
    let bad:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM json_each(?1)
        WHERE key IN ('desktopFolder','desktopSource','fileName') AND type NOT IN ('text','null'))",
        [&raw],|r|r.get(0)).map_err(err)?;
    check(!bad,"compound private metadata")?;
    let text=db.query_row("SELECT json_remove(?1,'$.desktopFolder','$.desktopSource','$.fileName')",
        [&raw],|r|r.get(0)).map_err(err)?;
    Ok(Some(Body::Report(kind,start,end,name.as_deref().map(source).transpose()?,text)))
}

fn select(db:&Connection,kind:u64,id:&str) -> Result<Option<Body>> {
    match kind {
        REPORT=>report(db,id),
        METRIC=>metric(db,id),
        SETTINGS=>db.query_row("SELECT CAST(json AS TEXT) FROM kv WHERE name='settings'",[],
            |r|r.get(0).map(Body::Settings)).optional().map_err(err),
        LINK=>{
            let anchor:Option<String>=db.query_row(
                "SELECT anchor_id FROM report_source_diagnostic_links WHERE report_id=?1",[id],
                |r|r.get(0)).optional().map_err(err)?;
            let Some(a)=anchor else {return Ok(None)};
            let Some(Body::Report(_,_,_,_,raw))=report(db,&a)? else {return Err("missing anchor".into())};
            Ok(Some(Body::Link(a,hash(raw.as_bytes()))))
        }
        RECEIPT=>db.query_row("SELECT revision,reports,rows,replaced FROM import_receipts WHERE operation_id=?1",
            [id],|r| Ok(Body::Receipt(r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(err),
        _=>Err("unknown collection".into()),
    }
}

// Never grant general deletion rights to a manual period import. The old
// report must be gone and a newly imported document must cover exactly the
// same period. The receipt itself is also verified by plan and finish.
fn exchanged_period(db: &Connection, client: &Client, kind: u64, id: &str) -> Result<bool> {
    if !matches!(kind, REPORT | LINK) { return Ok(false); }
    let prior: Option<(String,String,String)> = client.db.query_row(
        "SELECT report_type,period_start,period_end FROM reports
         WHERE id=?1 AND report_type IN ('week','month')", [id],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
    ).optional().map_err(err)?;
    let Some((ty, start, end)) = prior else { return Ok(false) };
    db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM reports WHERE id=?1) AND EXISTS(
           SELECT 1 FROM reports r
           JOIN import_receipts i ON i.operation_id=substr(r.id,8,64)
           JOIN record_edits e ON e.kind=?5 AND e.id=i.operation_id
           WHERE r.report_type=?2 AND r.period_start=?3 AND r.period_end=?4
             AND i.replaced>0 AND i.revision=?6 AND r.id LIKE 'native-%')",
        params![id,ty,start,end,RECEIPT,read_model::revision(db)?], |r|r.get(0)
    ).map_err(err)
}

pub(super) fn plan(db:&Connection, client:&Client, review:Review, initial:bool, delta:&mut Vec<Change>) -> Result<()> {
    let mut stmt=db.prepare("SELECT kind,id FROM record_edits ORDER BY kind,id").map_err(err)?;
    let mut cursor=stmt.query([]).map_err(err)?;
    while let Some(row)=cursor.next().map_err(err)? {
        let kind=row.get(0).map_err(err)?;
        let id:String=row.get(1).map_err(err)?;
        let k=prefix(kind,&id)?;
        let old=read_group(&client.db,&client.store,k)?;
        if !old.is_empty() { check(unpack(k,&old)?.0==id,"bucket collision")?; }
        let mut new=Pages::new();
        if let Some(body)=select(db,kind,&id)? {
            let rows=match &body {
                Body::Report(ty,a,b,_,raw)=>validate_report(db,&id,ty,a,b,raw)?,
                Body::Metric(_,_,_,_,rows)=>rows.len(),
                Body::Settings(s)=>{unique(db,s)?;core_settings(Some(s.clone()))?;0}
                _=>0,
            };
            let data=serde_json::to_string(&body).map_err(err)?;
            let mut counts=client.store.counters.borrow_mut();
            counts.records.selected+=1;
            counts.records.selected_rows+=rows;
            counts.records.body_bytes+=data.len();
            new=pack(k,&id,&data,&old)?;
        }
        if old==new { continue; }
        if !initial {
            if kind == RECEIPT && !new.is_empty() {
                check(old.is_empty(), "changed import receipt")?;
                verify_receipt(db, &id, read_model::revision(db)?, false)?;
            }
            if new.is_empty() && !review.remove {
                check(review.period_exchange && review.replace
                    && exchanged_period(db, client, kind, &id)?, "confirm deletion")?;
            }
            check(old.is_empty() || new.is_empty() || review.replace,"confirm replacement")?;
        }
        for &n in old.keys().filter(|n|!new.contains_key(n)) { delta.push(Change(n,None)); }
        for (n,item) in new {
            if old.get(&n)!=Some(&item) { delta.push(Change(n,Some(item))); }
        }
    }
    Ok(())
}

// A numeric-only patch keeps the verified row positions and all dimensions.
// For structural edits the full, stock parser is still authoritative.
fn patch_values(tx:&Transaction<'_>,store:&Store,h:&read_model::ReportHeader,raw:&str,n:usize) -> Result<bool> {
    let old:Option<String>=tx.query_row("SELECT CAST(r.json AS TEXT) FROM reports r
        JOIN report_row_index i ON i.report_id=r.id JOIN analysis_reports a USING(report_id)
        WHERE r.id=?1 AND r.report_type=?2 AND r.period_start=?3 AND r.period_end=?4
        AND r.source_name IS ?5 AND a.valid AND i.row_count=?6",
        params![h.id,h.report_type,h.period_start,h.period_end,h.source_name,n],|r|r.get(0)).optional().map_err(err)?;
    let Some(old)=old else { return Ok(false); };
    let mut previous:Value=serde_json::from_str(&old).map_err(err)?;
    let mut current:Value=serde_json::from_str(raw).map_err(err)?;
    let old_rows=previous["rows"].take();
    let new_rows=current["rows"].take();
    let saved=current["amount"].take();
    previous["amount"].take();
    previous["count"].take();
    current["count"].take();
    if current!=previous { return Ok(false); }
    let before=old_rows.as_array().ok_or("invalid base rows")?;
    let after=new_rows.as_array().ok_or("invalid new rows")?;
    check(before.len()==n && after.len()==n,"incomplete row index")?;
    let mut selected=Vec::new();
    for (i,(a,b)) in before.iter().zip(after).enumerate() {
        if a["organization"]!=b["organization"] || a["work"]!=b["work"] { return Ok(false); }
        if a["count"]!=b["count"] || a["amount"]!=b["amount"] { selected.push(i); }
    }
    check(saved.is_null() || saved.is_number(),"bad aggregate")?;
    let id=&h.id;
    let (warnings,shared):(i64,bool)=tx.query_row("SELECT warnings,shared_source_artifact
        FROM management_report_meta WHERE report_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
    let orgs=tx.prepare("SELECT ordinal,org FROM management_report_orgs WHERE report_id=?1 ORDER BY ordinal")
        .map_err(err)?.query_map([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))
        .map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    tx.execute("INSERT INTO v2_document_write VALUES(1,?1)",[id]).map_err(err)?;
    check(tx.execute("UPDATE reports SET json=?2 WHERE id=?1",params![id,raw.as_bytes()]).map_err(err)?==1,
        "lost report")?;
    tx.execute("DELETE FROM v2_document_write WHERE report_id=?1",[id]).map_err(err)?;
    store.stop(Fault::BeforeIndex)?;
    let changes=tx.total_changes();
    let mut stmt=tx.prepare("UPDATE report_rows SET count=?3,amount=?4 WHERE report_id=?1 AND row_index=?2
        AND organization=?5 AND work=?6 AND count IS ?7 AND amount IS ?8").map_err(err)?;
    for i in selected {
        let a=&before[i];
        let b=&after[i];
        check(stmt.execute(params![id,i,b["count"].as_f64(),b["amount"].as_f64(),
            b["organization"].as_str(),b["work"].as_str(),a["count"].as_f64(),a["amount"].as_f64()])
            .map_err(err)?==1,"index diverged")?;
    }
    // Keep the ordinary management invalidation trigger. Restore its small
    // dependent projection using the exact same NULL rule and SQLite SUM.
    let amount:Option<f64>=tx.query_row("SELECT CASE WHEN COUNT(*)=0 THEN 0
        WHEN COUNT(amount)=COUNT(*) THEN SUM(amount) END FROM report_rows WHERE report_id=?1",
        [id],|r|r.get(0)).map_err(err)?;
    check(amount.is_none_or(f64::is_finite),"aggregate overflow")?;
    tx.execute("INSERT INTO management_report_meta VALUES(?1,?2,?3,?4,?5)",
        params![id,amount,saved.as_f64(),warnings,shared]).map_err(err)?;
    for (ordinal,org) in orgs {
        tx.execute("INSERT INTO management_report_orgs VALUES(?1,?2,?3)",params![id,ordinal,org]).map_err(err)?;
    }
    let mut c=store.counters.borrow_mut();
    c.records.reports+=1;
    c.records.rows+=n;
    c.records.json_bytes+=raw.len();
    c.records.index_changes+=tx.total_changes()-changes;
    Ok(true)
}

fn write_report(tx:&Transaction<'_>,store:&Store,header:read_model::ReportHeader,raw:String) -> Result<()> {
    let id=&header.id;
    let n=validate_report(tx,id,&header.report_type,&header.period_start,&header.period_end,&raw)?;
    if let Some(name)=&header.source_name { check(source(name)? == *name, "noncanonical source")?; }
    check(!tx.query_row("SELECT EXISTS(SELECT 1 FROM composed_report_days WHERE report_id=?1)",[id],
        |r|r.get::<_,bool>(0)).map_err(err)?,"reserved composed id")?;
    if patch_values(tx,store,&header,&raw,n)? { return Ok(()); }
    tx.execute("INSERT INTO reports VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET
        report_type=?2,period_start=?3,period_end=?4,source_name=?5,json=?6",
        params![id,header.report_type,header.period_start,header.period_end,header.source_name,raw.as_bytes()]).map_err(err)?;
    tx.execute("DELETE FROM report_source_ownership WHERE report_id=?1",[id]).map_err(err)?;
    if let Some(name)=&header.source_name {
        tx.execute("INSERT INTO report_source_ownership VALUES(?1,?2,'','manual')",params![id,name]).map_err(err)?;
    }
    store.stop(Fault::BeforeIndex)?;
    let before=tx.total_changes();
    management::index_startup_report_in(tx,&header,&ManagementJob::new())?;
    check(tx.query_row("SELECT EXISTS(SELECT 1 FROM analysis_reports a JOIN report_row_index i USING(report_id)
        WHERE a.report_id=?1 AND a.valid AND i.row_count=?2)",params![id,n],|r|r.get(0)).map_err(err)?,
        "invalid period or incomplete raw index")?;
    // The ordinary parser stages this document. Release its temp table here,
    // within the measured operation, never on the next unrelated change.
    tx.execute_batch("DROP TABLE IF EXISTS temp.an_row; DROP TABLE IF EXISTS temp.an_org;
        DROP TABLE IF EXISTS temp.an_omitted; DROP TABLE IF EXISTS temp.management_org_stage;").map_err(err)?;
    let mut c=store.counters.borrow_mut();
    c.records.reports+=1;
    c.records.rows+=n;
    c.records.json_bytes+=raw.len();
    c.records.index_changes+=tx.total_changes()-before;
    Ok(())
}

fn write_metric(tx:&Connection,store:&Store,doc:metric_reports::MetricDocument) -> Result<()> {
    let kind=metric_reports::kind_by_id(&doc.kind)?;
    metric_reports::validate_document(&doc,&kind)?;
    check(source(&doc.source_name)? == doc.source_name, "noncanonical source")?;
    for row in &doc.rows {
        business_label(&row.dimension)?;
        if let Some(o)=&row.organization { business_label(o)?; }
    }
    let mut c=store.counters.borrow_mut();
    let old:Option<String>=tx.query_row("SELECT kind FROM metric_report_docs WHERE id=?1",
        [&doc.id],|r|r.get(0)).optional().map_err(err)?;
    if old.as_ref().is_some_and(|v|v!=&doc.kind) {
        c.records.metric_cells+=tx.execute("DELETE FROM metric_report_values WHERE report_id=?1",[&doc.id]).map_err(err)?;
    }
    c.records.metric_docs+=tx.execute("INSERT INTO metric_report_docs VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT(id) DO UPDATE SET kind=?2,start=?3,end=?4,source_name=?5,row_count=?6
        WHERE kind<>?2 OR start<>?3 OR end<>?4 OR source_name<>?5 OR row_count<>?6",
        params![doc.id,doc.kind,doc.start,doc.end,doc.source_name,doc.rows.len()]).map_err(err)?;
    c.records.metric_cells+=tx.execute("DELETE FROM metric_report_values WHERE report_id=?1 AND row_no>=?2",
        params![doc.id,doc.rows.len()]).map_err(err)?;
    let mut stmt=tx.prepare("INSERT INTO metric_report_values VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT(report_id,row_no,metric) DO UPDATE SET organization=?3,dimension=?4,value=?6
        WHERE organization IS NOT ?3 OR dimension<>?4 OR value<>?6").map_err(err)?;
    for (i,row) in doc.rows.iter().enumerate() {
        for (metric,v) in &row.values {
            c.records.metric_cells+=stmt.execute(params![doc.id,i,row.organization,row.dimension,metric,v]).map_err(err)?;
        }
    }
    Ok(())
}

fn write(tx:&Transaction<'_>,store:&Store,kind:u64,id:&str,body:Body) -> Result<()> {
    match (kind,body) {
        (REPORT,Body::Report(report_type,period_start,period_end,source_name,raw))=>{
            write_report(tx,store,read_model::ReportHeader {
                id:id.into(),report_type,period_start,period_end,source_name,
            },raw)?;
        }
        (METRIC,Body::Metric(kind,start,end,source_name,rows))=>{
            let rows=rows.into_iter().map(|MetricRow(organization,dimension,values)|metric_reports::MetricRow {
                organization,dimension,values:values.into_iter().map(|(k,v)|(k,f64::from_bits(v))).collect(),
            }).collect();
            write_metric(tx,store,metric_reports::MetricDocument {id:id.into(),kind,start,end,source_name,rows})?;
        }
        (SETTINGS,Body::Settings(raw)) if id=="settings"=>{
            unique(tx,&raw)?;
            core_settings(Some(raw.clone()))?;
            tx.execute("INSERT INTO kv VALUES('settings',?1) ON CONFLICT(name) DO UPDATE SET json=?1",[raw]).map_err(err)?;
        }
        (LINK,Body::Link(anchor,digest))=>{
            label(&anchor)?;
            check(valid_hash(&digest),"bad anchor hash")?;
            tx.execute("INSERT INTO report_source_diagnostic_links VALUES(?1,?2)",params![id,anchor]).map_err(err)?;
            tx.execute("INSERT INTO v2_link_hash VALUES(?1,?2)",params![id,digest]).map_err(err)?;
            store.counters.borrow_mut().records.links+=1;
        }
        (RECEIPT,Body::Receipt(rev,n,rows,replaced))=>{
            check(valid_hash(id) && rev>=0 && n>0 && rows>=0 && replaced>=0,"invalid technical receipt")?;
            tx.execute("INSERT OR REPLACE INTO import_receipts VALUES(?1,?2,?3,?4,?5)",
                params![id,rev,n,rows,replaced]).map_err(err)?;
            store.counters.borrow_mut().records.receipts+=1;
        }
        _=>return Err("wrong record type".into()),
    }
    Ok(())
}

fn remove(tx:&Connection,store:&Store,kind:u64,id:&str) -> Result<()> {
    let mut c=store.counters.borrow_mut();
    let n=match kind {
        REPORT=>{
            tx.execute("DELETE FROM report_source_ownership WHERE report_id=?1",[id]).map_err(err)?;
            tx.execute("DELETE FROM reports WHERE id=?1 AND NOT EXISTS(
                SELECT 1 FROM composed_report_days WHERE report_id=?1)",[id])
        }
        METRIC=>{
            c.records.metric_cells+=tx.execute("DELETE FROM metric_report_values WHERE report_id=?1",[id]).map_err(err)?;
            c.records.metric_docs+=1;
            tx.execute("DELETE FROM metric_report_docs WHERE id=?1",[id])
        }
        SETTINGS if id=="settings"=>tx.execute("DELETE FROM kv WHERE name='settings'",[]),
        LINK=>{
            c.records.links+=1;
            tx.execute("DELETE FROM v2_link_hash WHERE report_id=?1",[id]).map_err(err)?;
            tx.execute("DELETE FROM report_source_diagnostic_links WHERE report_id=?1",[id])
        }
        RECEIPT=>{
            c.records.receipts+=1;
            tx.execute("DELETE FROM import_receipts WHERE operation_id=?1",[id])
        }
        _=>return Err("unsupported deletion".into()),
    }.map_err(err)?;
    check(n==1,"lost record")
}

pub(super) fn apply(tx:&Transaction<'_>,store:&Store,keys:&[u64]) -> Result<()> {
    tx.execute_batch("CREATE TEMP TABLE applied_records(kind INTEGER,id TEXT,PRIMARY KEY(kind,id)) WITHOUT ROWID;").map_err(err)?;
    let mut update=Vec::new();
    for &base in keys.iter().filter(|k|**k>=BASE) {
        let kind=base/BASE;
        let pages=read_group(tx,store,base)?;
        let prior=owner(tx,base)?;
        let (id,new)=if pages.is_empty() {
            (prior.clone().ok_or("unknown deletion")?,None)
        } else {
            let (id,body)=unpack(base,&pages)?;
            check(prior.as_ref().is_none_or(|s|*s==id),"prefix collision")?;
            (id,Some(body))
        };
        tx.execute("INSERT INTO applied_records VALUES(?1,?2)",params![kind,id]).map_err(err)?;
        if new.is_none() {
            tx.execute("DELETE FROM v2_owners WHERE bucket=?1",[base]).map_err(err)?;
        } else if prior.is_none() {
            tx.execute("INSERT INTO v2_owners VALUES(?1,?2)",params![base,id]).map_err(err)?;
        }
        if kind==LINK && prior.is_some() { remove(tx,store,kind,&id)?; }
        update.push((kind,id,new));
    }
    for (kind,id,new) in update {
        if let Some(body)=new { write(tx,store,kind,&id,body)?; }
        else if kind!=LINK { remove(tx,store,kind,&id)?; }
    }
    Ok(())
}

fn verify_links(tx:&Connection,id:&str) -> Result<()> {
    let link:Option<(String,String)>=tx.query_row("SELECT l.anchor_id,h.digest FROM report_source_diagnostic_links l
        JOIN v2_link_hash h USING(report_id) WHERE l.report_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
    // A legacy DELETE trigger can hide an omitted tombstone. The logical
    // edge, its stored version and its immutable owner must all agree.
    let bound=owner(tx,prefix(LINK,id)?)?;
    check(bound.as_deref()==link.as_ref().map(|_|id),"link owner mismatch")?;
    let expected:Option<Option<String>>=tx.query_row("SELECT json_extract(CAST(json AS TEXT),'$.sourceDiagnosticsReport')
        FROM reports WHERE id=?1",[id],|r|r.get(0)).optional().map_err(err)?;
    check(expected.flatten().as_ref()==link.as_ref().map(|l|&l.0),"diagnostic link mismatch")?;
    if let Some((anchor,digest))=link {
        let raw:String=tx.query_row("SELECT CAST(r.json AS TEXT) FROM reports r JOIN report_source_diagnostic_links l
            ON r.id=l.report_id WHERE r.id=?1 AND l.anchor_id=r.id
            AND json_type(CAST(r.json AS TEXT),'$.sourceDiagnostics')='object'",[anchor],|r|r.get(0)).map_err(err)?;
        check(hash(raw.as_bytes())==digest,"changed anchor")?;
    }
    Ok(())
}

fn verify_receipt(tx:&Connection,op:&str,revision:i64,history:bool) -> Result<()> {
    let receipt:Option<(i64,i64,i64)>=tx.query_row("SELECT revision,reports,rows FROM import_receipts
        WHERE operation_id=?1",[op],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(err)?;
    // An expression index on reports prevents SQLite's incremental BLOB writer
    // from opening even unrelated columns. Use the existing binary id index.
    check(valid_hash(op), "bad operation identity")?;
    let mut stmt=tx.prepare("SELECT id,json_array_length(CAST(json AS TEXT),'$.rows') FROM reports
        WHERE id GLOB ?1").map_err(err)?;
    let mut c=stmt.query([format!("native-{op}*")]).map_err(err)?;
    let (mut count,mut rows)=(0,0);
    while let Some(r)=c.next().map_err(err)? {
        let id:String=r.get(0).map_err(err)?;
        check(id.strip_prefix(&format!("native-{op}-")).and_then(|s|s.parse::<u64>().ok()).is_some(),
            "bad native identity")?;
        count+=1;
        rows+=r.get::<_,i64>(1).map_err(err)?;
    }
    check(match receipt {
        None=>count==0,
        // An import receipt describes the original batch. After a later
        // deletion or replacement only a subset of its IDs may survive.
        Some((rev,n,total))=>rev<=revision && ((count==n && total==rows)
            || (history && rev<revision && count<n && rows<=total)),
    },"receipt does not describe current reports")
}

pub(super) fn finish(tx:&Transaction<'_>,store:&Store,keys:&[u64]) -> Result<()> {
    let meta=installed_catalog(tx,store)?;
    let mut operations=BTreeSet::new();
    let mut links=BTreeSet::new();
    let mut stmt=tx.prepare("SELECT kind,id FROM applied_records").map_err(err)?;
    let mut rows=stmt.query([]).map_err(err)?;
    while let Some(r)=rows.next().map_err(err)? {
        let id:String=r.get(1).map_err(err)?;
        match r.get::<_,u64>(0).map_err(err)? {
            REPORT=>{
                check(keys.contains(&0),"report without revision")?;
                let overlap:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM reports a JOIN reports b
                    ON a.report_type=b.report_type AND a.id<>b.id
                    AND b.period_start BETWEEN date(a.period_start,'-30 days') AND a.period_end
                    AND b.period_end>=a.period_start WHERE a.id=?1)",[&id],|r|r.get(0)).map_err(err)?;
                check(!overlap,"duplicate or overlapping report period")?;
                if let Some(op)=id.strip_prefix("native-").and_then(|s|s.split_once('-').map(|v|v.0)) {
                    if valid_hash(op) { operations.insert(op.to_owned()); }
                }
                let mut children=tx.prepare("SELECT report_id FROM report_source_diagnostic_links WHERE anchor_id=?1").map_err(err)?;
                for child in children.query_map([&id],|r|r.get::<_,String>(0)).map_err(err)? { links.insert(child.map_err(err)?); }
                links.insert(id);
            }
            METRIC=>{
                check(keys.contains(&5),"metric without revision")?;
                let clash:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM metric_report_docs a JOIN metric_report_docs b
                    ON a.kind=b.kind AND a.source_name=b.source_name AND a.id<>b.id
                    AND a.start<=b.end AND b.start<=a.end WHERE a.id=?1)",[id],|r|r.get(0)).map_err(err)?;
                check(!clash,"overlapping source metrics")?;
            }
            SETTINGS=>{
                check(keys.contains(&0),"settings without revision")?;
                analytics::rebuild_settings_index(tx)?;
                store.counters.borrow_mut().records.settings+=1;
            }
            LINK=>{ links.insert(id); }
            RECEIPT=>{ operations.insert(id); }
            _=>return Err("unsupported owner".into()),
        }
    }
    drop(rows);
    drop(stmt);
    tx.execute_batch("DROP TABLE IF EXISTS temp.an_members; DROP TABLE IF EXISTS temp.an_descriptors;").map_err(err)?;
    for id in links { verify_links(tx,&id)?; }
    for op in operations { verify_receipt(tx,&op,meta.revision,true)?; }
    for &k in keys.iter().filter(|&&k|(6..BASE).contains(&k)) {
        let d=date(k)?;
        check(tx.query_row("SELECT count(*)<=1 FROM reports WHERE report_type='day' AND period_start=?1",
            [d],|r|r.get(0)).map_err(err)?,"duplicate composed day")?;
    }
    tx.execute_batch("DROP TABLE temp.applied_records").map_err(err)
}

// Resolve exactly one existing record bucket. Unchanged labels, links and
// numeric bit patterns come from the authenticated local projection.
pub(super) fn edit(client:&Client,request:author::Request<'_>,meta:&Catalog,delta:&mut Vec<Change>)->Result<()> {
    use author::Request;
    let (kind,id)=match &request {
        Request::Document(id,_) => (REPORT,*id),
        Request::Cell(id,_,_,_) => (METRIC,*id),
        Request::Settings(_) => (SETTINGS,"settings"),
        _=>return Err("not a record".into()),
    };
    let k=prefix(kind,id)?;
    let old=read_group(&client.db,&client.store,k)?;
    let (owner,mut body)=unpack(k,&old)?;
    check(owner==id,"wrong record identity")?;
    let n=match (request,&mut body) {
        (Request::Document(_,input),Body::Report(ty,start,end,_,raw))=>{
            let count=validate_report(&client.db,id,ty,start,end,input)?;
            *raw=input.into();
            count
        }
        (Request::Cell(_,row,key,value),Body::Metric(_,_,_,_,rows))=>{
            check(value.is_finite(),"invalid metric")?;
            *rows.get_mut(row).and_then(|r|r.2.get_mut(key)).ok_or("metric cell missing")?=value.to_bits();
            rows.len()
        }
        (Request::Settings(input),Body::Settings(raw))=>{
            let core=core_settings(Some(input.to_owned()))?;
            if core!=meta.settings { delta.push(Change(3,Some(Item::Settings(core)))); }
            *raw=input.into();
            0
        }
        _=>return Err("wrong typed mutation".into()),
    };
    let data=serde_json::to_string(&body).map_err(err)?;
    let new=pack(k,id,&data,&old)?;
    let mut c=client.store.counters.borrow_mut();
    c.records.selected+=1;
    c.records.selected_rows+=n;
    c.records.body_bytes+=data.len();
    for k in old.keys().filter(|n|!new.contains_key(n)) { delta.push(Change(*k,None)); }
    for (key,item) in new {
        if old.get(&key)!=Some(&item) { delta.push(Change(key,Some(item))); }
    }
    Ok(())
}

#[test]
fn startup_validates_only_display_fields_as_names() {
    let validate = |name: &str| core_settings(Some(serde_json::json!({
        "orgNames":["Бригада"],"groups":[{"id":"a","name":name,"works":[]}],"catalog":[]
    }).to_string()));
    for name in [".", "..", "Труба/", "м//шт.", "Метр / / Штука"] {
        assert!(validate(name).is_ok(), "{name}");
        assert!(source(name).is_err());
    }
    for name in ["/local", "   /root", "//server/x", "https://host", "C:/folder", r"C:\x", "../file",
        "Имя/../секция", "Узел/./файл", "x//../a", "x / .. / y", "пароль.xlsx", "password=value", "a\0b"] {
        assert!(validate(name).is_err(), "{name}");
    }
}
