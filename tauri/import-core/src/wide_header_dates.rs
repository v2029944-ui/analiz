//! Text and Excel cell dates accepted in wide report headers.
use super::*;

pub(super) fn month_header_date(
    value: &str,
    cell_kind: &str,
    patterns: &Patterns,
) -> Result<Option<Parts>> {
    if !matches!(cell_kind, "s" | "str" | "inlineStr") {
        return Ok(None);
    }
    let text = value.trim();
    let bytes = text.as_bytes();
    if bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4].iter().chain(&bytes[5..]).all(u8::is_ascii_digit)
    {
        let first = parse_start(&format!("{text}-01"))?;
        return Ok(Some(Parts {
            year: Some(first.year()),
            suffix: None,
            month: first.month(),
            day: 1,
        }));
    }
    date_parts(&format!("1 {text}"), "inlineStr", false, false, patterns)
}

pub(super) fn period_header_date(
    value: &str,
    cell_kind: &str,
    styled: bool,
    date1904: bool,
    period_kind: &str,
    patterns: &Patterns,
) -> Result<Option<Parts>> {
    if let Some(parts) = date_parts(value, cell_kind, styled, date1904, patterns)? {
        return Ok(Some(parts));
    }
    if period_kind == "detect-day" || !matches!(cell_kind, "s" | "str" | "inlineStr") {
        return Ok(None);
    }
    let text = value.trim();
    static RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^(?:(?:отч[её]тный\s+)?период\s*[:=]?\s*)?(?:с\s+)?(\d{4}-\d{2}-\d{2}|\d{1,2}[./]\d{1,2}[./]\d{4})\s*(?:по|[–—-])\s*(\d{4}-\d{2}-\d{2}|\d{1,2}[./]\d{1,2}[./]\d{4})$"
    ).unwrap()
    });
    if let Some(range) = RANGE.captures(text) {
        let parse = |raw: &str| -> Result<NaiveDate> {
            let fmt = if raw.contains('.') {
                "%d.%m.%Y"
            } else if raw.contains('/') {
                "%d/%m/%Y"
            } else {
                "%Y-%m-%d"
            };
            NaiveDate::parse_from_str(raw, fmt)
                .map_err(|_| fail("В заголовке Excel указана некорректная дата."))
        };
        let first = parse(&range[1])?;
        if shared_period_end(first, period_kind)? != parse(&range[2])? {
            return Err(fail(
                "Диапазон дат в заголовке Excel не соответствует выбранному периоду.",
            ));
        }
        return Ok(Some(Parts {
            year: Some(first.year()),
            suffix: None,
            month: first.month(),
            day: first.day(),
        }));
    }
    Ok(None)
}

pub(super) fn date_parts(
    value: &str,
    kind: &str,
    styled: bool,
    date1904: bool,
    p: &Patterns,
) -> Result<Option<Parts>> {
    if kind == "d" {
        return Ok(typed_excel_date(value).map(|d| Parts {
            year: Some(d.year()),
            suffix: None,
            month: d.month(),
            day: d.day(),
        }));
    }
    if !["s", "str", "inlineStr"].contains(&kind) {
        if let Ok(n) = value.parse::<f64>() {
            if n >= if date1904 { 0. } else { 1. } && n < 2958466. && (styled || n >= 20000.) {
                let d = excel_serial_date(n, date1904)?;
                return Ok(Some(Parts {
                    year: Some(d.year()),
                    suffix: None,
                    month: d.month(),
                    day: d.day(),
                }));
            }
        }
    }
    let text = value.trim_matches(report_stage::js_space).to_lowercase();
    let text = p.strip_prefix.replace(&text, "");
    let text = p.strip_suffix.replace(&text, "");
    let suffix = text.strip_suffix("г.").or_else(|| text.strip_suffix('г'));
    let text = suffix
        .filter(|s| s.chars().last().is_some_and(report_stage::js_space))
        .map(|s| s.trim_end_matches(report_stage::js_space))
        .unwrap_or(&text);
    if let Some(c) = p.iso.captures(text) {
        return Ok(Some(Parts {
            year: Some(c[1].parse()?),
            suffix: None,
            month: c[2].parse()?,
            day: c[3].parse()?,
        }));
    }
    if let Some(c) = p.numeric.captures(text) {
        let y = c.get(3).map(|s| s.as_str());
        return Ok(Some(Parts {
            year: y.filter(|s| s.len() == 4).map(str::parse).transpose()?,
            suffix: y.filter(|s| s.len() == 2).map(str::parse).transpose()?,
            month: c[2].parse()?,
            day: c[1].parse()?,
        }));
    }
    if let Some(c) = p.text.captures(text) {
        let month = [
            "январ",
            "феврал",
            "март",
            "апрел",
            "ма",
            "июн",
            "июл",
            "август",
            "сентябр",
            "октябр",
            "ноябр",
            "декабр",
        ]
        .iter()
        .position(|m| {
            if *m == "ма" {
                c[2].starts_with("май") || c[2].starts_with("мая")
            } else {
                c[2].starts_with(m)
            }
        });
        if let Some(m) = month {
            return Ok(Some(Parts {
                year: c.get(3).map(|y| y.as_str().parse()).transpose()?,
                suffix: None,
                month: m as u32 + 1,
                day: c[1].parse()?,
            }));
        }
    }
    Ok(None)
}
