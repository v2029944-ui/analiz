//! Export only the formatted, selected blocks. The renderer cannot choose a
//! filesystem path, supply file bytes or replace a previously published file.
use super::{database::local_parent, err, exchange::Client, Result, Stamp};
use crate::storage::{check_local_cache, file_publish::write_new_file_checked};
use serde::Deserialize;
use std::{collections::HashSet, fs, io::Write, path::{Path, PathBuf}};

const INVALID: &str = "Проверьте состав и размер выбранных блоков отчёта.";
const CHOOSE: &str = "Выберите новый файл CSV в локальной папке вне хранилища отчётов.";
const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportSheet {
    pub meta: Vec<[String; 2]>,
    pub blocks: Vec<ReportBlock>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportBlock {
    pub kind: String,
    pub title: String,
    pub caption: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub footer: Option<Vec<String>>,
}

pub(super) struct PreparedCsv {
    pub actor: String,
    pub stamp: Stamp,
    pub ticket: String,
    target: PathBuf,
    content: Vec<u8>,
}

fn decimal(s: &str) -> bool {
    let Some(unsigned) = s.strip_prefix(['-', '+']) else { return false };
    let (whole, fraction) = unsigned.split_once(',').unwrap_or((unsigned, "0"));
    let mut groups = whole.split(['\u{a0}', '\u{202f}']);
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    digits(groups.next().unwrap_or("")) && groups.all(|g| g.len() == 3 && digits(g)) && digits(fraction)
}

fn quoted(out: &mut Vec<u8>, value: &str, numeric: bool) -> Result<()> {
    if value.contains('\0') || value.len() > LIMIT.saturating_sub(out.len()) {
        return Err(INVALID.into());
    }
    out.push(b'"');
    // A leading apostrophe protects label cells in spreadsheet programs.
    // Signed, formatted numbers stay numeric, including non-breaking spaces.
    let trimmed = value.trim_start_matches(|c: char| c.is_whitespace() || c.is_control() || c == '\u{feff}');
    if value.starts_with(['\r', '\n', '\t']) ||
        trimmed.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']) && !(numeric && decimal(value)) {
        out.push(b'\'');
    }
    for part in value.split_inclusive('"') {
        out.extend_from_slice(part.as_bytes());
        if part.ends_with('"') { out.push(b'"'); }
    }
    out.push(b'"');
    if out.len() > LIMIT { return Err(INVALID.into()); }
    Ok(())
}

impl ReportSheet {
    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        let width = self.blocks.iter().map(|b| b.headers.len()).max().ok_or(INVALID)?;
        if !(1..=5).contains(&self.blocks.len()) || !(2..=38).contains(&width)
            || !(1..=32).contains(&self.meta.len()) {
            return Err(INVALID.into());
        }
        let mut content = b"\xef\xbb\xbf".to_vec();
        let mut record = |tag: &str, title: &str, cells: &[String], first_number: usize| {
            quoted(&mut content, tag, false)?;
            content.push(b';');
            quoted(&mut content, title, false)?;
            for i in 0..width {
                content.push(b';');
                quoted(&mut content, cells.get(i).map_or("", String::as_str), i >= first_number)?;
            }
            if content.len() > LIMIT - 2 { return Err(INVALID.into()); }
            content.extend_from_slice(b"\r\n");
            Ok::<(),String>(())
        };
        let names: Vec<_> = (1..=width).map(|n| format!("Значение {n}")).collect();
        record("Тип", "Раздел", &names, width)?;
        for [label, value] in &self.meta {
            record("Сведения", label, std::slice::from_ref(value), width)?;
        }
        let mut seen = HashSet::new();
        for block in &self.blocks {
            let first_number = match block.kind.as_str() {
                "detail" => 4,
                "table" | "chart" | "trend" | "comparison" => 1,
                _ => return Err(INVALID.into()),
            };
            if !seen.insert(&block.kind) || block.title.trim().is_empty() || block.headers.len() <= first_number {
                return Err(INVALID.into());
            }
            if !block.caption.is_empty() {
                record("Описание", &block.title, std::slice::from_ref(&block.caption), width)?;
            }
            record("Столбцы", &block.title, &block.headers, width)?;
            for row in &block.rows {
                if row.len() != block.headers.len() { return Err(INVALID.into()); }
                record("Строка", &block.title, row, first_number)?;
            }
            if let Some(footer) = &block.footer {
                if footer.len() != block.headers.len() { return Err(INVALID.into()); }
                record("Итог", &block.title, footer, first_number)?;
            }
        }
        Ok(content)
    }
}

fn destination(path: &Path, root: &Path) -> Result<PathBuf> {
    let parent = local_parent(path)?;
    check_local_cache(parent)?;
    let file = path.file_name().and_then(|n| n.to_str()).ok_or(CHOOSE)?;
    if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("csv")) || file.contains(':') {
        return Err(CHOOSE.into());
    }
    let dest = fs::canonicalize(parent).map_err(err)?.join(file);
    if dest.starts_with(fs::canonicalize(root).map_err(err)?) || dest.try_exists().map_err(err)? {
        return Err(CHOOSE.into());
    }
    Ok(dest)
}

impl PreparedCsv {
    pub fn prepare(client: &Client, root: &Path, path: &Path, actor: &str, stamp: Stamp, sheet: &ReportSheet) -> Result<Self> {
        let target = destination(path, root)?;
        let content = sheet.encode()?;
        let _guard = client.guard_output(&stamp)?;
        Ok(Self { actor: actor.into(), stamp, ticket: client.ticket()?, target, content })
    }

    pub fn publish(self, client: &Client, root: &Path) -> Result<()> {
        let target = destination(&self.target, root)?;
        if target != self.target { return Err(CHOOSE.into()); }
        let mut guard = None;
        write_new_file_checked(&target, |out| out.write_all(&self.content).map_err(err), || {
            if destination(&target, root)? != self.target { return Err(CHOOSE.into()); }
            guard = Some(client.guard_output(&self.stamp)?);
            Ok(())
        })
    }
}
