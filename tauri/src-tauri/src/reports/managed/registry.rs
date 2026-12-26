use super::{Column, Layout, Result};
use crate::storage::labels::unified_normalized;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Division {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub unit: String,
    pub required: bool,
    pub nonnegative: bool,
    pub digits: u8,
}

/// Only raw columns may be operands. No references to other expressions,
/// callbacks, workbook formulas or client-supplied SQL.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Formula {
    Sum { field: usize },
    Ratio {
        numerator: usize,
        denominator: usize,
        #[serde(with = "coefficient")]
        factor: f64,
    },
}

// A JSON number can lose one ULP in the configured decoder. That changes
// the hash of an immutable version. Persist and send a round-trip decimal
// string so SQLite, the wire and the designer use the same binary64.
mod coefficient {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &f64, out: S) -> Result<S::Ok, S::Error> {
        let text = if (1e-8..1e12).contains(value) {
            value.to_string()
        } else {
            format!("{value:e}")
        };
        out.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<f64, D::Error> {
        let text = String::deserialize(input)?;
        if text.len() <= 350 {
            if let Ok(n) = text.parse::<f64>() {
                if n.is_finite() && n > 0.0 { return Ok(n); }
            }
        }
        Err(D::Error::custom("Введите конечный положительный коэффициент."))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub fields: Vec<Field>,
    pub result: String,
    pub unit: String,
    pub digits: u8,
    pub formula: Formula,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub id: String,
    pub name: String,
    pub description: String,
    pub classic: bool,
    pub archived: bool,
    /// Version numbers are one-based. Versions may only be appended.
    pub versions: Vec<Definition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub definition: usize,
    pub layout: Layout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub view: String,
    pub archived: bool,
    pub versions: Vec<Mapping>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub divisions: [Division; 4],
    pub sources: Vec<Source>,
    pub views: Vec<View>,
    pub profiles: Vec<Profile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    AddSource { name: String },
    UpdateSource { id: String, name: String, index: usize, archived: bool },
    RenameDivision { id: String, name: String },
    AddView { name: String, description: String, definition: Definition },
    UpdateView { id: String, name: String, description: String, archived: bool },
    Define { view: String, definition: Definition },
    AddProfile { view: String, name: String, mapping: Mapping },
    Remap { profile: String, mapping: Mapping },
    UpdateProfile { id: String, name: String, archived: bool },
}

fn label(name: &str, limit: usize) -> Result<()> {
    if name.trim()!=name || name.chars().any(char::is_control) ||
        name.chars().count()>limit || unified_normalized(name).is_empty() {
        return Err(format!("Проверьте название. Допускается от 1 до {limit} знаков без переносов."));
    }
    Ok(())
}

fn names<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut used = HashSet::new();
    for name in names {
        label(name, 120)?;
        if !used.insert(unified_normalized(name)) {
            return Err("Название уже используется. Проверьте также архив.".into());
        }
    }
    Ok(())
}

pub(super) fn id(db: &Connection) -> Result<String> {
    db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0)).map_err(super::err)
}

pub(super) fn valid_id(s: &str) -> bool {
    s.len()==32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Definition {
    pub(super) fn input_count(&self) -> usize {
        self.fields.len()
    }

    pub(super) fn validate_values(&self, values: &[Option<f64>], cell: impl Fn(usize) -> String)
        -> Result<()> {
        if values.len() != self.input_count() {
            return Err("Число значений отличается от определения вида.".into());
        }
        for (i,(value,field)) in values.iter().zip(&self.fields).enumerate() {
            match value {
                None if field.required => return Err(format!("{} Заполните поле «{}».",cell(i),field.name)),
                Some(n) if !n.is_finite() || field.nonnegative && *n<0.0 =>
                    return Err(format!("{} Недопустимое число в поле «{}».",cell(i),field.name)),
                _ => {}
            }
        }
        Ok(())
    }

    fn classic() -> Self {
        let field = |name: &str, digits| Field {
            name: name.into(), unit: String::new(), digits, required:false, nonnegative:false,
        };
        Self {
            fields:vec![field("Сумма",2),field("Количество",0)],
            result:"Среднее по заполненным строкам".into(), unit:String::new(), digits:2,
            formula:Formula::Ratio{numerator:0,denominator:1,factor:1.0},
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !(1..=32).contains(&self.fields.len()) || self.digits > 8 {
            return Err("Нужно от 1 до 32 полей. Точность от 0 до 8 знаков.".into());
        }
        names(self.fields.iter().map(|f| f.name.as_str()))?;
        for field in &self.fields {
            if field.digits>8 || field.unit.chars().count()>40 || field.unit.chars().any(char::is_control) {
                return Err("Проверьте единицу и точность поля.".into());
            }
        }
        label(&self.result,120)?;
        if self.unit.chars().count()>40 || self.unit.chars().any(char::is_control) {
            return Err("Проверьте единицу результата.".into());
        }
        let raw = |n:usize| self.fields.get(n).ok_or_else(|| "Формула ссылается на неизвестное исходное поле.".to_string());
        match self.formula {
            Formula::Sum { field } => {
                if raw(field)?.unit != self.unit {
                    return Err("У суммы должна быть единица исходного поля.".into());
                }
            }
            Formula::Ratio { numerator,denominator,factor } => {
                let (a,b)=(raw(numerator)?,raw(denominator)?);
                if numerator==denominator || !factor.is_finite() || factor<=0.0 {
                    return Err("Укажите разные поля и положительный коэффициент.".into());
                }
                if self.unit=="%" && (factor!=100.0 || a.unit!=b.unit) {
                    return Err("Для процента нужны сопоставимые единицы и коэффициент 100.".into());
                }
            }
        }
        Ok(())
    }
}

impl Layout {
    pub fn validate(&self, definition: &Definition) -> Result<()> {
        let sheet = self.sheet.strip_prefix("xl/worksheets/").and_then(|s|s.strip_suffix(".xml"));
        if !sheet.is_some_and(|s| !s.is_empty() && s.len()<=100 &&
            s.bytes().all(|b| b.is_ascii_alphanumeric() || b==b'_' || b==b'-')) ||
            self.header==0 || self.start<=self.header || self.start>100_000 ||
            self.columns.len()!=definition.input_count()+2 {
            return Err("Укажите лист, строку заголовков, первую строку данных и все столбцы.".into());
        }
        let mut indexes = HashSet::new();
        for Column {index,..} in &self.columns {
            if !(1..=2048).contains(index) || !indexes.insert(index) {
                return Err("Каждому полю нужен отдельный столбец Excel.".into());
            }
        }
        names(self.columns.iter().map(|c|c.title.as_str()))
    }
}

impl View {
    pub fn definition(&self, version:usize) -> Result<&Definition> {
        version.checked_sub(1).and_then(|i|self.versions.get(i))
            .ok_or_else(||"Неизвестная версия определения. Обновите список.".into())
    }
}

impl Profile {
    pub fn mapping(&self, version:usize) -> Result<&Mapping> {
        version.checked_sub(1).and_then(|i|self.versions.get(i))
            .ok_or_else(||"Неизвестная версия профиля Excel.".into())
    }
}

impl Registry {
    pub(super) fn new(db:&Connection, names:[String;4]) -> Result<Self> {
        let mut divisions = names.map(|name| Division { id:String::new(), name });
        for d in &mut divisions { d.id=id(db)?; }
        let view=View {
            id:id(db)?,name:"Выполненные работы".into(),description:String::new(),
            classic:true,archived:false,versions:vec![Definition::classic()],
        };
        let catalog=Self{divisions,sources:vec![],views:vec![view],profiles:vec![]};
        catalog.validate()?;
        Ok(catalog)
    }

    pub fn view(&self, id:&str) -> Result<&View> {
        self.views.iter().find(|v|v.id==id).ok_or_else(||"Вид отсутствует в этой базе.".into())
    }

    pub fn profile(&self, id:&str) -> Result<&Profile> {
        self.profiles.iter().find(|p|p.id==id).ok_or_else(||"Профиль Excel отсутствует в этой базе.".into())
    }

    pub fn source(&self, id:&str) -> Result<&Source> {
        self.sources.iter().find(|s|s.id==id).ok_or_else(||"Источник отсутствует в этой базе.".into())
    }

    pub(super) fn validate(&self) -> Result<()> {
        let mut ids=HashSet::new();
        for key in self.divisions.iter().map(|d|&d.id)
            .chain(self.sources.iter().map(|s|&s.id))
            .chain(self.views.iter().map(|v|&v.id))
            .chain(self.profiles.iter().map(|p|&p.id)) {
            if !valid_id(key) || !ids.insert(key) {
                return Err("Нарушена уникальность идентификаторов в справочнике.".into());
            }
        }
        names(self.divisions.iter().map(|d|d.name.as_str()))?;
        names(self.sources.iter().map(|s|s.name.as_str()))?;
        names(self.views.iter().map(|v|v.name.as_str()))?;
        if self.views.iter().filter(|v|v.classic).count()!=1 {
            return Err("Нужен один исходный вид работ.".into());
        }
        for v in &self.views {
            if v.versions.is_empty() || v.description.len()>4096 || v.description.contains('\0') ||
                v.classic && (v.archived || v.versions!=[Definition::classic()]) {
                return Err("Недопустимое описание или версия вида.".into());
            }
            for spec in &v.versions { spec.validate()?; }
        }
        let mut profiles=HashSet::new();
        for p in &self.profiles {
            label(&p.name,120)?;
            if !profiles.insert((&p.view,unified_normalized(&p.name))) || p.versions.is_empty() {
                return Err("Проверьте название и версию профиля Excel.".into());
            }
            let view=self.view(&p.view)?;
            for m in &p.versions { m.layout.validate(view.definition(m.definition)?)?; }
        }
        Ok(())
    }


    pub(super) fn extends(&self, old: &Registry) -> Result<()> {
        let mut compatible = self.divisions.iter().zip(&old.divisions).all(|(a,b)| a.id == b.id);
        compatible &= old.sources.iter().all(|s| self.source(&s.id).is_ok());
        compatible &= old.views.iter().all(|v| self.view(&v.id)
            .is_ok_and(|n| n.classic == v.classic && n.versions.starts_with(&v.versions)));
        compatible &= old.profiles.iter().all(|p| self.profile(&p.id)
            .is_ok_and(|n| n.view == p.view && n.versions.starts_with(&p.versions)));
        if !compatible {
            return Err("В новой редакции потеряна связь или изменена опубликованная версия.".into());
        }
        Ok(())
    }

    fn current(&self, key: &str) -> Result<&View> {
        self.view(key).and_then(|v| if v.archived {
            Err("Сначала восстановите вид из архива.".into())
        } else { Ok(v) })
    }

    fn check_mapping(&self, view: &str, mapping: &Mapping) -> Result<()> {
        let active = self.current(view)?;
        if active.versions.len() != mapping.definition {
            return Err("Обновите профиль для действующей версии вида.".into());
        }
        mapping.layout.validate(active.definition(mapping.definition)?)
    }

    pub(super) fn edited(&self, db: &Connection, command: Edit) -> Result<Self> {
        let mut result = self.clone();
        let absent = || String::from("Объект отсутствует. Обновите список.");
        match command {
            Edit::AddSource { name } => result.sources.push(Source { id:id(db)?, name, archived:false }),
            Edit::UpdateSource { id, name, index, archived } => {
                let position = result.sources.iter().position(|s| s.id==id).ok_or_else(absent)?;
                if index >= result.sources.len() { return Err("Проверьте порядок источников.".into()); }
                result.sources.remove(position);
                result.sources.insert(index,Source { id,name,archived });
            }
            Edit::RenameDivision { id, name } => {
                let item = result.divisions.iter_mut().find(|d| d.id==id).ok_or_else(absent)?;
                item.name = name;
            }
            Edit::AddView { name, description, definition } => {
                result.views.push(View {
                    id:id(db)?, name, description, classic:false, archived:false, versions:vec![definition],
                });
            }
            Edit::UpdateView { id, name, description, archived } => {
                let v = result.views.iter_mut().find(|v| v.id==id).ok_or_else(absent)?;
                if v.classic { return Err("Встроенный вид защищён от изменения.".into()); }
                v.name = name;
                v.description = description;
                v.archived = archived;
            }
            Edit::Define { view, definition } => {
                if self.current(&view)?.classic { return Err("У встроенного вида фиксированная формула.".into()); }
                let v = result.views.iter_mut().find(|v| v.id==view).ok_or_else(absent)?;
                if v.versions.last()!=Some(&definition) { v.versions.push(definition); }
            }
            Edit::AddProfile { view, name, mapping } => {
                self.check_mapping(&view, &mapping)?;
                result.profiles.push(Profile { id:id(db)?, name, view, archived:false, versions:vec![mapping] });
            }
            Edit::Remap { profile, mapping } => {
                let p = result.profiles.iter_mut().find(|p| p.id==profile).ok_or_else(absent)?;
                if p.archived { return Err("Сначала восстановите профиль из архива.".into()); }
                self.check_mapping(&p.view, &mapping)?;
                if p.versions.last()!=Some(&mapping) { p.versions.push(mapping); }
            }
            Edit::UpdateProfile { id, name, archived } => {
                let p = result.profiles.iter_mut().find(|p| p.id==id).ok_or_else(absent)?;
                self.current(&p.view)?;
                p.name = name;
                p.archived = archived;
            }
        }
        result.validate()?;
        result.extends(self)?;
        Ok(result)
    }
}
