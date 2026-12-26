//! Read only the approved XLSX handle. The temporary stage never owns a live database.
use super::{Column, Layout, RawRow, Workbook};
use serde::Serialize;
use crate::storage::{labels::unified_normalized, opened_file_path};
use analiz_import_core::{Cell, Limits, Stage, StageArea};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::AtomicBool,
};

const BAD_BOOK: &str = "Не удалось проверить книгу XLSX. Проверьте формат и размер файла.";
const STAGE_ERROR: &str = "Не удалось подготовить временные данные проверки XLSX.";
const CHANGED: &str = "Книга изменилась. Выберите файл и повторите проверку.";
const BAD_HEADER: &str = "Заголовки XLSX не совпадают с профилем или повторяются.";
const MAX_ROWS: usize = 10_000;

pub(super) fn read(file: &File, stage: &Path, layout: &Layout) -> Result<Workbook, String> {
    let limits = Limits::default();
    let mapping = Mapping::new(layout, limits)?;
    inspect(file, stage, |book| {
        let sheets = book.sheet_names().map_err(|_| BAD_BOOK)?;
        if sheets.iter().filter(|(_, name)| name == &layout.sheet).count() != 1 {
            return Err("Лист профиля отсутствует или неоднозначен.".into());
        }
        check_merges(book, layout)?;
        Ok(Workbook {
            rows: mapping.rows(book)?,
            digest: book.source_hash.clone(),
        })
    })
}

#[derive(Debug, Serialize)]
pub struct SheetRef {
    pub name: String,
    pub key: String,
}

#[derive(Debug, Serialize)]
pub struct HeaderSample {
    pub sheets: Vec<SheetRef>,
    pub sheet: String,
    pub columns: Vec<Column>,
}

pub(super) fn headers(file: &File, stage: &Path, selected: Option<&str>, header: u32)
    -> Result<HeaderSample, String> {
    if !(1..100_000).contains(&header) { return Err("Укажите строку заголовков.".into()); }
    inspect(file, stage, |book| {
        let sheets = book.sheet_names().map_err(|_| BAD_BOOK)?.into_iter()
            .map(|(name, key)| SheetRef { name, key }).collect::<Vec<_>>();
        let sheet = match selected {
            Some(key) => key.to_owned(),
            None => sheets.first().ok_or(BAD_BOOK)?.key.clone(),
        };
        if sheets.iter().filter(|s| s.key == sheet).count() != 1 { return Err(BAD_BOOK.into()); }
        let mut columns = Vec::new();
        let mut cursor = book.page_cursor(header, 1).map_err(|_| BAD_BOOK)? - 1;
        'page: loop {
            let page = book.page(&sheet, cursor, 100).map_err(|_| STAGE_ERROR)?;
            if page.is_empty() { break; }
            for cell in page {
                let (line,index) = coordinates(&cell.address).ok_or(BAD_BOOK)?;
                if line != header { break 'page; }
                let next = book.page_cursor(line,index).map_err(|_| BAD_BOOK)?;
                if next <= cursor { return Err(BAD_BOOK.into()); }
                cursor = next;
                let title = cell.value.trim();
                if title.is_empty() { continue; }
                check_kind(&cell)?;
                if title.chars().count() > 120 || title.chars().any(char::is_control) {
                    return Err(format!("Сократите заголовок в ячейке {}.", cell.address));
                }
                columns.push(Column { index, title: title.to_owned() });
            }
        }
        Ok(HeaderSample { sheets, sheet, columns })
    })
}

fn inspect<T>(file: &File, stage: &Path, inspect_book: impl FnOnce(&Stage<'_>) -> Result<T, String>)
    -> Result<T, String> {
    let limits = Limits::default();
    let path = opened_file_path(file).map_err(|_| BAD_BOOK)?;
    // StageArea recovers import-* on open. Never run that on the caller's directory.
    let private = tempfile::tempdir_in(stage).map_err(|_| STAGE_ERROR)?;
    let area = StageArea::open(private.path().to_owned()).map_err(|_| STAGE_ERROR)?;
    let cancel = AtomicBool::new(false);
    let mut reader = file.try_clone().map_err(|_| BAD_BOOK)?;
    let position = reader.stream_position().map_err(|_| BAD_BOOK)?;
    let result = (|| {
        let source = file.try_clone().map_err(|_| BAD_BOOK)?;
        let book = area
            .ingest_opened(path.clone(), source, limits, &cancel, |_| {})
            .map_err(|_| BAD_BOOK)?;
        let result = inspect_book(&book)?;
        // ingest_opened checks before and after unpacking. Recheck after decoding
        // without reopening the source by name. Clones share the file position.
        reader.rewind().map_err(|_| CHANGED)?;
        let mut hash = Sha256::new();
        let size = io::copy(&mut (&reader).take(limits.archive_bytes + 1), &mut hash)
            .map_err(|_| CHANGED)?;
        if size > limits.archive_bytes
            || format!("{:x}", hash.finalize()) != book.source_hash
            || opened_file_path(file).map_err(|_| CHANGED)? != path
        {
            return Err(CHANGED.into());
        }
        Ok(result)
    })();
    reader.seek(SeekFrom::Start(position)).map_err(|_| CHANGED)?;
    result
}

// Stage::page omits merge metadata. Consult only the just-created private stage.
// A merged area has one stored value, never infer the missing neighbors from it.
fn check_merges(book: &Stage<'_>, layout: &Layout) -> Result<(), String> {
    let db = Connection::open_with_flags(
        book.path().join("stage.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| STAGE_ERROR)?;
    let mut overlaps = db
        .prepare(
            "SELECT EXISTS(SELECT 1 FROM merges WHERE sheet=?1 AND ?2 BETWEEN c AND end_col
             AND (?3 BETWEEN r AND end_row OR end_row>=?4) AND (r<>end_row OR c<>end_col))",
        )
        .map_err(|_| STAGE_ERROR)?;
    for col in &layout.columns {
        let merged: bool = overlaps
            .query_row(
                rusqlite::params![layout.sheet, col.index, layout.header, layout.start],
                |row| row.get(0),
            )
            .map_err(|_| STAGE_ERROR)?;
        if merged {
            return Err(format!("В столбце {} есть объединённые ячейки. Разделите их.", col.index));
        }
    }
    Ok(())
}

struct Mapping<'a> {
    layout: &'a Layout,
    slots: HashMap<u32, usize>,
    headers: HashMap<String, u32>,
}

impl<'a> Mapping<'a> {
    fn new(layout: &'a Layout, limits: Limits) -> Result<Self, String> {
        if !(3..=34).contains(&layout.columns.len())
            || layout.header == 0
            || layout.header >= layout.start
            || layout.start > limits.rows
            || !layout.sheet.starts_with("xl/worksheets/")
            || !layout.sheet.ends_with(".xml")
        {
            return Err("Проверьте лист, строки и число столбцов профиля XLSX.".into());
        }
        let mut slots = HashMap::new();
        let mut headers = HashMap::new();
        for (slot, col) in layout.columns.iter().enumerate() {
            let title = unified_normalized(&col.title);
            if !(1..=limits.columns).contains(&col.index)
                || slots.insert(col.index, slot).is_some()
                || title.is_empty()
                || headers.insert(title, col.index).is_some()
            {
                return Err(BAD_HEADER.into());
            }
        }
        Ok(Self {
            layout,
            slots,
            headers,
        })
    }

    fn rows(&self, book: &Stage<'_>) -> Result<Vec<RawRow>, String> {
        let mut rows = Vec::new();
        let mut current = RawRow::empty(0, self.slots.len() - 2);
        let mut headers_seen = 0;
        let mut cursor = 0;
        loop {
            let page = book
                .page(&self.layout.sheet, cursor, 100)
                .map_err(|_| STAGE_ERROR)?;
            if page.is_empty() {
                break;
            }
            for cell in page {
                let (line, column) = coordinates(&cell.address).ok_or(BAD_BOOK)?;
                let next = book.page_cursor(line, column).map_err(|_| BAD_BOOK)?;
                if next <= cursor {
                    return Err(BAD_BOOK.into());
                }
                cursor = next;
                let slot = self.slots.get(&column).copied();
                if line == self.layout.header {
                    let title = unified_normalized(cell.value.trim());
                    let matched = self.headers.get(&title);
                    if matched.is_some_and(|&expected| expected != column) {
                        return Err(BAD_HEADER.into());
                    }
                    if slot.is_some() {
                        check_kind(&cell)?;
                        if matched.is_none() {
                            return Err(format!("{BAD_HEADER} Ячейка {}.", cell.address));
                        }
                        headers_seen += 1;
                    }
                    continue;
                }
                let Some(slot) = slot.filter(|_| line >= self.layout.start) else {
                    continue;
                };
                if headers_seen != self.slots.len() {
                    return Err(BAD_HEADER.into());
                }
                check_kind(&cell)?;
                if cell.value.trim().is_empty() {
                    continue;
                }
                if line != current.line {
                    current.finish(&mut rows, self.layout)?;
                    current = RawRow::empty(line, self.slots.len() - 2);
                }
                match slot {
                    0 => current.division = cell.value,
                    1 => current.work = cell.value,
                    _ => current.values[slot - 2] = Some(number(&cell)?),
                }
            }
        }
        current.finish(&mut rows, self.layout)?;
        if headers_seen != self.slots.len() {
            return Err(BAD_HEADER.into());
        }
        if rows.is_empty() {
            return Err("На выбранном листе нет строк данных.".into());
        }
        Ok(rows)
    }
}

impl RawRow {
    fn empty(line: u32, count: usize) -> Self {
        Self {
            line,
            division: String::new(),
            work: String::new(),
            values: vec![None; count],
        }
    }

    fn finish(self, rows: &mut Vec<Self>, layout: &Layout) -> Result<(), String> {
        if self.line == 0 {
            return Ok(());
        }
        if rows.len() >= MAX_ROWS {
            return Err("В XLSX больше 10 000 строк данных. Уменьшите число строк.".into());
        }
        if self.division.is_empty() || self.work.is_empty() || self.work.len() > 65_536 {
            let index = usize::from(!self.division.is_empty());
            return Err(format!("{} Проверьте подразделение и работу.", layout.position(index, self.line)));
        }
        rows.push(self);
        Ok(())
    }
}

impl Layout {
    pub(super) fn position(&self, slot: usize, row: u32) -> String {
        let Some(column) = self.columns.get(slot) else { return format!("Строка {row}.") };
        let mut n = column.index;
        let mut letters = String::new();
        while n != 0 {
            n -= 1;
            letters.insert(0, char::from(b'A' + (n % 26) as u8));
            n /= 26;
        }
        format!("Ячейка {letters}{row}.")
    }
}

fn coordinates(address: &str) -> Option<(u32, u32)> {
    let split = address.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = address.split_at(split);
    if digits.starts_with('0') || letters.is_empty() {
        return None;
    }
    let mut column = 0u32;
    for letter in letters.bytes() {
        if !letter.is_ascii_uppercase() {
            return None;
        }
        column = column
            .checked_mul(26)?
            .checked_add(u32::from(letter - b'A' + 1))?;
    }
    Some((digits.parse().ok()?, column))
}

fn check_kind(cell: &Cell) -> Result<(), String> {
    if cell.formula || !matches!(cell.kind.as_str(), "" | "n" | "str" | "s" | "inlineStr") {
        return Err(format!("В ячейке {} нужна величина или текст без формулы.", cell.address));
    }
    Ok(())
}

fn number(cell: &Cell) -> Result<f64, String> {
    let input = cell.value.trim().replace(',', ".");
    let invalid = || format!("Проверьте числовое значение в ячейке {}.", cell.address);
    let value = input.parse::<f64>().map_err(|_| invalid())?;
    // A nonzero mantissa can underflow to a finite zero. An exponent
    // containing nonzero digits does not make a literal zero nonzero.
    let mut mantissa = input.bytes().take_while(|b| !matches!(b, b'e' | b'E'));
    if !value.is_finite() || (value == 0.0 && mantissa.any(|d| matches!(d, b'1'..=b'9'))) {
        return Err(invalid());
    }
    Ok(value)
}

#[cfg(test)]
#[path = "tests/workbook_tests.rs"]
mod tests;
