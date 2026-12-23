//! Convert the text of the import editor to the exact options used by preview
//! and apply. Only workbook conversion decides whether the file matches them.
use super::*;

#[cfg(test)]
mod tests;
use analiz_import_core::{TripleMapping, WideMapping, WideSequentialPeriod};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportForm {
    pub kind: String,
    pub date: String,
    pub organizations: Vec<String>,
    pub layout: ImportLayout,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ImportLayout {
    Legacy { form: LegacyForm },
    Wide { form: WideForm },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LegacyForm {
    pub sheet: String,
    pub mappings: Option<Vec<ColumnSet>>,
    pub period_dates: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnSet {
    pub header: String,
    pub work: String,
    pub count: String,
    pub amount: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WideForm {
    pub year: String,
    pub sheets: Vec<String>,
    pub selected: Option<Vec<SheetChoice>>,
    pub mapping: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetChoice {
    pub name: String,
    pub period: String,
}

fn column(input: &str) -> Result<u32, String> {
    column_in(input, Limits::default().columns)
}

fn column_in(input: &str, maximum: u32) -> Result<u32, String> {
    let label = input.trim();
    if !(1..=3).contains(&label.len()) || !label.bytes().all(|c| c.is_ascii_alphabetic()) {
        return Err("Укажите буквы столбца Excel.".into());
    }
    let column = label.bytes().fold(0, |n, c| {
        n * 26 + u32::from(c.to_ascii_uppercase() - b'A' + 1)
    });
    if column > maximum {
        return Err("Столбец вне допустимого диапазона.".into());
    }
    Ok(column)
}

fn legacy_columns(rows: Vec<ColumnSet>, maximum: u32) -> Result<Vec<TripleMapping>, String> {
    if !(1..=64).contains(&rows.len()) {
        return Err("Укажите от 1 до 64 наборов столбцов.".into());
    }
    let mut used = BTreeSet::new();
    rows.into_iter()
        .map(|r| {
            let header_row = r
                .header
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=60_000).contains(n))
                .ok_or("Укажите номер строки заголовка от 1 до 60000.")?;
            let (work_col, count_col, amount_col) =
                (column_in(&r.work, maximum)?, column_in(&r.count, maximum)?, column_in(&r.amount, maximum)?);
            if work_col == count_col || work_col == amount_col || count_col == amount_col {
                return Err(
                    "Работа, количество и сумма должны находиться в разных столбцах.".into(),
                );
            }
            for (n, label) in [
                (work_col, r.work),
                (count_col, r.count),
                (amount_col, r.amount),
            ] {
                if !used.insert(n) {
                    return Err(format!(
                        "Столбец {} указан в нескольких наборах.",
                        label.trim().to_ascii_uppercase()
                    ));
                }
            }
            Ok(TripleMapping {
                header_row,
                work_col,
                count_col,
                amount_col,
            })
        })
        .collect()
}

fn sheet_label(name: &str) -> Result<String, String> {
    if name.starts_with('"') || name.contains(['\r', '\n']) {
        serde_json::to_string(name).map_err(|err| err.to_string())
    } else {
        Ok(name.to_owned())
    }
}

fn wide_line(
    line: &str,
    labels: &BTreeMap<String, String>,
) -> Result<(String, WideMapping), String> {
    // Split from the right because a worksheet name can contain semicolons.
    let mut columns = Vec::with_capacity(5);
    let mut prefix = line;
    while columns.len() < 5 {
        let Some((name, cell)) = prefix.rsplit_once(';') else {
            break;
        };
        prefix = name;
        columns.push(cell.trim());
        if columns.len() < 3 {
            continue;
        }
        let Some(name) = labels.get(prefix).or_else(|| labels.get(prefix.trim())) else {
            continue;
        };
        let header = cell.trim();
        if header.is_empty() {
            return Err("Неполная ручная настройка листа.".into());
        }
        let Ok(header_row) = header.parse::<u32>() else {
            continue;
        };
        if header_row == 0 || header_row > Limits::default().rows {
            return Err("Укажите номер заголовка листа.".into());
        }
        columns.reverse();
        if columns[1].is_empty() || columns[2].is_empty() {
            return Err("Неполная ручная настройка листа.".into());
        }
        let total = |index| {
            columns
                .get(index)
                .copied()
                .filter(|s: &&str| !s.is_empty())
                .map(column)
                .transpose()
        };
        let (total_count_col, total_amount_col) = (total(3)?, total(4)?);
        if total_amount_col.is_some() && total_count_col.is_none() {
            return Err(format!(
                "Для листа «{name}» укажите столбец итогового количества вместе с итоговой суммой."
            ));
        }
        return Ok((
            name.clone(),
            WideMapping {
                header_row,
                work_col: column(columns[1])?,
                first_day_col: column(columns[2])?,
                total_count_col,
                total_amount_col,
            },
        ));
    }
    Err("Проверьте имя листа и столбцы в ручной настройке.".into())
}

fn valid_date(value: &str) -> bool {
    value.len() == 10
        && NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .is_ok_and(|date| date.year() > 0 && date.to_string() == value)
}

impl ImportForm {
    fn resolve(self) -> Result<PartsWorkbook, String> {
        let Self {
            kind,
            date,
            organizations,
            layout,
        } = self;
        if !matches!(kind.as_str(), "day" | "week" | "month") {
            return Err("Выберите день, неделю или месяц.".into());
        }
        let start = if kind == "month" && !date.is_empty() {
            format!("{date}-01")
        } else {
            date
        };
        let organizations: [String; 4] = organizations
            .try_into()
            .ok()
            .filter(|orgs: &[String; 4]| orgs.iter().all(|org| !org.trim().is_empty()))
            .ok_or("Настройте четыре подразделения.")?;
        match layout {
            ImportLayout::Legacy { form } => {
                if !valid_date(&start) {
                    return Err("Укажите первую дату отчётного периода.".into());
                }
                if form.sheet.is_empty() {
                    return Err("Выберите лист для проверки.".into());
                }
                if form
                    .period_dates
                    .as_ref()
                    .is_some_and(|dates| dates.len() > 684 || dates.iter().any(|v| !valid_date(v)))
                {
                    return Err("Некорректная дата набора.".into());
                }
                // Form parsing grants no access. The selected stage enforces
                // the narrower limit for personal and automatic imports.
                let maximum = if kind == "day" { Limits::shared_manual().columns } else { Limits::default().columns };
                Ok(PartsWorkbook::Legacy {
                    options: LegacyOptions {
                        kind,
                        start,
                        organizations,
                        sheet: form.sheet,
                        mappings: form.mappings.map(|rows| legacy_columns(rows, maximum)).transpose()?,
                        period_dates: form.period_dates,
                    },
                })
            }
            ImportLayout::Wide { form } => {
                if !start.is_empty() && !valid_date(&start) {
                    return Err("Укажите корректную дату первого периода.".into());
                }
                form.resolve(WideOptions {
                    kind,
                    start: (!start.is_empty()).then_some(start),
                    organizations,
                    ..Default::default()
                })
            }
        }
    }
}

impl WideForm {
    fn resolve(self, mut options: WideOptions) -> Result<PartsWorkbook, String> {
        if !self.year.trim().is_empty() {
            options.year = Some(
                self.year
                    .trim()
                    .parse::<i32>()
                    .ok()
                    .filter(|n| (1900..=9999).contains(n))
                    .ok_or("Укажите год от 1900 до 9999.")?,
            );
        }
        let explicit = self.selected.is_some();
        if let Some(selected) = self.selected {
            if selected.is_empty() {
                return Err("Отметьте хотя бы один лист.".into());
            }
            if selected.len() > 12 {
                return Err("Не более 12 листов за импорт.".into());
            }
            for choice in selected {
                let name = choice.name;
                if !self.sheets.contains(&name) || options.sheets.contains(&name) {
                    return Err("Проверьте выбранные листы Excel.".into());
                }
                if choice.period != "dates" {
                    if options.kind != "day" || options.start.is_some() {
                        return Err("Последовательные колонки доступны для дневных отчётов без ручной начальной даты.".into());
                    }
                    let year = options
                        .year
                        .ok_or("Подтвердите год для последовательных дневных колонок.")?;
                    let quarter = match choice.period.as_str() {
                        "year" => None,
                        "q1" => Some(1),
                        "q2" => Some(2),
                        "q3" => Some(3),
                        "q4" => Some(4),
                        _ => return Err("Укажите корректный квартал.".into()),
                    };
                    options
                        .sequential_periods
                        .insert(name.clone(), WideSequentialPeriod { year, quarter });
                }
                options.sheets.push(name);
            }
        }
        let mut labels = BTreeMap::new();
        for name in self.sheets {
            labels.insert(sheet_label(&name)?, name);
        }
        for line in self.mapping.lines().filter(|line| !line.trim().is_empty()) {
            let (name, mapping) = wide_line(line, &labels)?;
            if explicit && !options.sheets.contains(&name) {
                return Err(format!(
                    "Отметьте лист «{name}» или удалите его строку из ручной настройки."
                ));
            }
            if options.mappings.insert(name.clone(), mapping).is_some() {
                return Err(format!("Лист «{name}» указан в ручной настройке дважды. Оставьте одну строку для этого листа."));
            }
            if options.mappings.len() > 12 {
                return Err("Не более 12 листов за импорт.".into());
            }
        }
        Ok(PartsWorkbook::Wide { options })
    }
}

#[tauri::command]
pub async fn native_import_form(form: ImportForm) -> Result<PartsWorkbook, String> {
    form.resolve()
}

#[tauri::command]
pub async fn native_import_periods(
    kind: String,
    start: String,
    count: usize,
) -> Result<Vec<String>, String> {
    analiz_import_core::default_period_dates(&kind, &start, count)
        .map_err(|error| error.to_string())
}
