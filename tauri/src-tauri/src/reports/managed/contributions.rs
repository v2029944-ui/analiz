//! SQLite projection of an immutable document and its searchable row marks.
use super::{
    database::{INCOMPATIBLE, MAX_BODY}, digest, document::Document, err, registry::valid_id,
    Binding, Period, Registry, Result,
};
use rusqlite::{params, Connection};
use serde::Serialize;

/// The indexed projection is checked against its payload whenever it is read.
/// Updating one address never renumbers imports from another source or period.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Entry {
    pub id: String,
    pub view: String,
    pub source: String,
    pub period: Period,
    pub definition: usize,
    pub file_hash: String,
    pub fact_hash: String,
    pub checksum: String,
    pub parts_hash: String,
}

impl Entry {
    pub fn for_doc(id:String, doc:&Document, bytes:&[u8]) -> Result<Self> {
        let parts_hash = digest(&super::parts::Manifest::split(&id,doc)?.0.bytes()?);
        Ok(Self {
            id, view:doc.binding.view.clone(),source:doc.binding.source.clone(),
            period:doc.binding.period.clone(),definition:doc.binding.definition,
            file_hash:doc.file_hash.clone(),fact_hash:doc.fact_hash.clone(),checksum:digest(bytes),parts_hash,
        })
    }

    pub fn read(row:&rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id:row.get(0)?,view:row.get(1)?,source:row.get(2)?,
            period:Period { first:row.get(3)?, last:row.get(4)? },
            definition:row.get(5)?,file_hash:row.get(6)?,fact_hash:row.get(7)?,checksum:row.get(8)?,parts_hash:row.get(9)?,
        })
    }

    pub fn load(&self, db:&Connection, registry:&Registry) -> Result<Document> {
        let bytes:Vec<u8>=db.query_row(
            "SELECT body FROM contributions WHERE id=?1 AND length(body)<=?2",
            params![self.id,MAX_BODY],|r|r.get(0),
        ).map_err(|_|INCOMPATIBLE)?;
        let doc=Document::checked(&bytes,registry)?;
        if !valid_id(&self.id) || *self!=Self::for_doc(self.id.clone(),&doc,&bytes)? {
            return Err(INCOMPATIBLE.into());
        }
        Ok(doc)
    }

    // Distinct sources may own the same whole period. A partial overlap
    // cannot be allocated to individual days, even across two sources.
    pub fn same_period(&self, binding: &Binding) -> Result<bool> {
        if !binding.intersects(&self.view, &self.period) {
            return Ok(false);
        }
        if self.period != binding.period {
            return Err(format!("{OVERLAP} Уже занято с {} по {}.", self.period.first, self.period.last));
        }
        Ok(true)
    }

    pub fn matches(&self, b:&Binding) -> bool {
        self.view==b.view && self.source==b.source && self.period==b.period
    }

    pub fn put(db:&Connection, id:&str, doc:&Document) -> Result<Self> {
        if !valid_id(id) { return Err(INCOMPATIBLE.into()); }
        let bytes=doc.bytes()?;
        let entry=Self::for_doc(id.to_owned(),doc,&bytes)?;
        let conflict:bool=db.query_row(
            "SELECT EXISTS(SELECT 1 FROM contributions WHERE view_id=?1 AND first_day<=?3
             AND last_day>=?2 AND (first_day<>?2 OR last_day<>?3))",
            params![entry.view,entry.period.first,entry.period.last], |r|r.get(0),
        ).map_err(err)?;
        if conflict { return Err(OVERLAP.into()); }
        let n=db.execute(
            "INSERT INTO contributions
             (id,view_id,source_id,first_day,last_day,definition,file_hash,fact_hash,checksum,parts_hash,body)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET definition=excluded.definition, file_hash=excluded.file_hash,
                fact_hash=excluded.fact_hash,checksum=excluded.checksum,parts_hash=excluded.parts_hash,body=excluded.body
             WHERE view_id=excluded.view_id AND source_id=excluded.source_id
                AND first_day=excluded.first_day AND last_day=excluded.last_day",
            params![id,entry.view,entry.source,entry.period.first,entry.period.last,entry.definition,
                    entry.file_hash,entry.fact_hash,entry.checksum,entry.parts_hash,bytes],
        ).map_err(err)?;
        if n!=1 { return Err(INCOMPATIBLE.into()); }
        db.execute("DELETE FROM active_marks WHERE document=?1", [id]).map_err(err)?;
        let mut stmt=db.prepare("INSERT INTO active_marks(mark,document,occurrences) VALUES(?1,?2,?3)")
            .map_err(err)?;
        for (mark,count) in doc.marks()? {
            stmt.execute(params![mark,id,count]).map_err(err)?;
        }
        Ok(entry)
    }
}

pub(super) const OVERLAP: &str =
    "В этом виде есть частично пересекающийся период. Уточните границы без распределения по дням.";
pub(super) const SELECT: &str =
    "SELECT id,view_id,source_id,first_day,last_day,definition,file_hash,fact_hash,checksum,parts_hash FROM contributions ";

pub(super) fn entries(db:&Connection) -> Result<Vec<Entry>> {
    let mut stmt=db.prepare(&format!("{SELECT}ORDER BY id")).map_err(err)?;
    let rows=stmt.query_map([], Entry::read).map_err(err)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
}
