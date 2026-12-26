//! Each active contribution has one typed payload. File names, paths, workbook
//! tokens, UI settings and discarded imports never enter this format.
use super::{
    database::{INCOMPATIBLE, MAX_BODY}, digest, encoded, err,
    Definition, Mapping, Registry, Result, Workbook,
};
use crate::storage::labels::{label, unified_normalized};
use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub first: String,
    pub last: String,
}

pub(super) fn date(text: &str) -> Result<NaiveDate> {
    if text.len() == 10 && text.is_ascii() {
        if let Ok(day) = NaiveDate::parse_from_str(text,"%Y-%m-%d") {
            if day.year() > 0 && day.to_string()==text { return Ok(day); }
        }
    }
    Err("Укажите существующую дату в формате ГГГГ-ММ-ДД.".into())
}

impl Period {
    pub(super) fn range(&self) -> Result<(NaiveDate,NaiveDate)> {
        let first = date(&self.first)?;
        let last = date(&self.last)?;
        if first > last { return Err("Дата начала позже даты конца.".into()); }
        Ok((first,last))
    }

    pub fn validate(&self) -> Result<()> {
        let (first,last) = self.range()?;
        let month = first.day()==1 && last.with_day(1)==Some(first)
            && last.succ_opt().is_some_and(|d|d.day()==1);
        if !month && !matches!((last-first).num_days(),0|6) {
            return Err("Для вклада выберите один день, семь дней или полный календарный месяц.".into());
        }
        Ok(())
    }

    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.first<=other.last && other.first<=self.last
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub view: String,
    pub definition: usize,
    pub profile: String,
    pub version: usize,
    pub source: String,
    pub period: Period,
}

impl Binding {
    pub(super) fn intersects(&self, view: &str, period: &Period) -> bool {
        self.view == view && self.period.overlaps(period)
    }

    pub(super) fn resolve<'a>(&self, registry:&'a Registry, writing:bool) -> Result<(&'a Definition,&'a Mapping)> {
        self.period.validate()?;
        let source = registry.source(&self.source)?;
        let view = registry.view(&self.view)?;
        let profile = registry.profile(&self.profile)?;
        let mapping = profile.mapping(self.version)?;
        let spec = view.definition(self.definition)?;
        if profile.view!=view.id || mapping.definition!=self.definition {
            return Err("Профиль Excel относится к другому виду или версии.".into());
        }
        if writing {
            if source.archived || view.archived || profile.archived {
                return Err("Источник, вид или профиль в архиве. Выберите действующий вариант.".into());
            }
            if view.versions.len()!=self.definition || profile.versions.len()!=self.version {
                return Err("Версия изменилась. Выберите действующий профиль Excel.".into());
            }
        }
        Ok((spec,mapping))
    }
}

// Preserve the exact parsed binary64 values across JSON decoders, including
// machines with a different shortest-decimal conversion. This representation
// is private to stored facts, never the public numerical result.
mod stored_numbers {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(values:&[Option<f64>], serializer:S) -> Result<S::Ok,S::Error> {
        values.iter().map(|n|n.map(f64::to_bits)).collect::<Vec<_>>().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer:D) -> Result<Vec<Option<f64>>,D::Error> {
        let bits = Vec::<Option<u64>>::deserialize(deserializer)?;
        Ok(bits.into_iter().map(|n|n.map(f64::from_bits)).collect())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Row {
    pub division: String,
    pub work: String,
    #[serde(with = "stored_numbers")]
    pub values: Vec<Option<f64>>,
}

impl Row {
    fn validate(&self, registry:&Registry, spec:&Definition, cell: impl Fn(usize) -> String) -> Result<()> {
        if !registry.divisions.iter().any(|d|d.id==self.division) {
            return Err("Неизвестное подразделение.".into());
        }
        if self.work.trim().is_empty() || self.work.contains('\0') || label(&self.work).is_err() {
            return Err(format!("{} Проверьте название работы.",cell(1)));
        }
        spec.validate_values(&self.values, |index| cell(index + 2))
    }

    pub(super) fn fingerprint(&self) -> Result<[u8;32]> {
        Ok(Sha256::digest(encoded(self, MAX_BODY)?).into())
    }
}

fn multiset(rows:&[Row]) -> Result<String> {
    let mut marks = rows.iter().map(Row::fingerprint).collect::<Result<Vec<_>>>()?;
    marks.sort_unstable();
    let mut hash = Sha256::new();
    for mark in marks { hash.update(mark); }
    Ok(format!("{:x}",hash.finalize()))
}

pub(super) fn valid_hash(value:&str) -> bool {
    value.len()==64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    pub binding: Binding,
    pub file_hash: String,
    pub fact_hash: String,
    pub rows: Vec<Row>,
}

impl Document {
    pub(super) fn prepare(registry:&Registry, binding:Binding, book:Workbook) -> Result<Self> {
        let (spec,mapping) = binding.resolve(registry,true)?;
        if book.rows.is_empty() || book.rows.len()>10_000 || !valid_hash(&book.digest) {
            return Err("В книге необходимо от одной до 10 000 строк.".into());
        }
        let mut rows=Vec::with_capacity(book.rows.len());
        for raw in book.rows {
            let title=unified_normalized(&raw.division);
            let division=registry.divisions.iter().find(|d| unified_normalized(&d.name)==title)
                .ok_or_else(||format!("{} Проверьте название подразделения.",mapping.layout.position(0,raw.line)))?;
            let values = raw.values.into_iter().map(|cell|cell.map(|v|if v==0.0 {0.0} else {v})).collect();
            let row=Row { division:division.id.clone(),work:raw.work,values };
            row.validate(registry,spec,|slot|mapping.layout.position(slot,raw.line))?;
            rows.push(row);
        }
        let fact_hash=multiset(&rows)?;
        let doc=Self { binding, file_hash:book.digest,fact_hash,rows };
        doc.bytes()?;
        Ok(doc)
    }

    pub(super) fn marks(&self) -> Result<std::collections::BTreeMap<String, usize>> {
        let mut marks = std::collections::BTreeMap::new();
        for row in &self.rows {
            let key = digest(&encoded(row, MAX_BODY)?);
            *marks.entry(key).or_default() += 1;
        }
        Ok(marks)
    }

    pub(super) fn verify_marks(&self, db: &Connection, id: &str) -> Result<()> {
        let mut stmt = db.prepare("SELECT mark,occurrences FROM active_marks WHERE document=?1").map_err(err)?;
        let entries = stmt.query_map([id], |r| Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
        let found = entries.collect::<rusqlite::Result<std::collections::BTreeMap<String,usize>>>().map_err(err)?;
        if found != self.marks()? { return Err(INCOMPATIBLE.into()); }
        Ok(())
    }

    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        encoded(self, MAX_BODY)
    }

    pub(super) fn checked(bytes:&[u8], registry:&Registry) -> Result<Self> {
        if bytes.len()>MAX_BODY { return Err(INCOMPATIBLE.into()); }
        let doc:Self=serde_json::from_slice(bytes).map_err(|_|INCOMPATIBLE)?;
        let (spec,_)=doc.binding.resolve(registry,false)?;
        if !valid_hash(&doc.file_hash) || doc.rows.is_empty() || doc.rows.len()>10_000 {
            return Err(INCOMPATIBLE.into());
        }
        for row in &doc.rows { row.validate(registry,spec, |_|String::new())?; }
        if multiset(&doc.rows)?!=doc.fact_hash { return Err(INCOMPATIBLE.into()); }
        Ok(doc)
    }
}
