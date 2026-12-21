//! Shared synthetic two-header XLSX for library and desktop command tests.
use std::{fs, io::Write, path::Path};
use zip::{write::SimpleFileOptions, ZipWriter};

pub(crate) fn fixture_at(
    path: &Path,
    days: usize,
    zero: bool,
    blank_last: bool,
    bad_source: bool,
    start: &str,
    title: &str,
) {
    let mut z = ZipWriter::new(fs::File::create(path).unwrap());
    let mut sheet = String::from(
        "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Работа</t></is></c>",
    );
    fn cell(sheet: &mut String, col: usize, row: usize, text: &str, numeric: bool) {
        let mut n = col;
        let mut letters = String::new();
        while n > 0 {
            n -= 1;
            letters.insert(0, (b'A' + (n % 26) as u8) as char);
            n /= 26;
        }
        let address = format!("{letters}{row}");
        if numeric {
            sheet.push_str(&format!("<c r=\"{address}\"><v>{text}</v></c>"));
        } else {
            sheet.push_str(&format!(
                "<c r=\"{address}\" t=\"inlineStr\"><is><t>{text}</t></is></c>"
            ));
        }
    }
    sheet = sheet.replace("<t>Работа</t>", &format!("<t>{title}</t>"));
    let start: chrono::NaiveDate = start.parse().unwrap();
    for day in 0..days {
        let date = (start + chrono::Duration::days(day as i64)).to_string();
        cell(&mut sheet, day * 2 + 2, 1, &date, false);
        cell(&mut sheet, day * 2 + 3, 1, &date, false);
    }
    cell(&mut sheet, days * 2 + 2, 1, "Итого за период", false);
    cell(&mut sheet, days * 2 + 3, 1, "Итого за период", false);
    sheet.push_str("</row><row r=\"2\">");
    for day in 0..=days {
        cell(&mut sheet, day * 2 + 2, 2, "Количество", false);
        cell(&mut sheet, day * 2 + 3, 2, "Сумма", false);
    }
    sheet.push_str("</row>");
    for (row, label) in [(3, "СМУ16"), (4, "Work"), (5, "Итого")] {
        sheet.push_str(&format!("<row r=\"{row}\">"));
        cell(&mut sheet, 1, row, label, false);
        for day in 0..days {
            if blank_last && day == days - 1 || zero && row == 4 {
                continue;
            }
            cell(
                &mut sheet,
                day * 2 + 2,
                row,
                if zero { "0" } else { "1" },
                true,
            );
            cell(
                &mut sheet,
                day * 2 + 3,
                row,
                if zero { "0" } else { "2" },
                true,
            );
        }
        let available = days - usize::from(blank_last);
        let count = if zero { 0 } else { available };
        if bad_source && row == 4 {
            cell(&mut sheet, days * 2 + 2, row, "bad", false);
        } else {
            cell(
                &mut sheet,
                days * 2 + 2,
                row,
                &(count + usize::from(bad_source)).to_string(),
                true,
            );
        }
        cell(
            &mut sheet,
            days * 2 + 3,
            row,
            &(count * 2).to_string(),
            true,
        );
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");
    for (name,data) in [("xl/worksheets/sheet1.xml",sheet),("xl/workbook.xml","<workbook xmlns:r=\"r\"><sheets><sheet name=\"Data\" r:id=\"r1\"/></sheets></workbook>".into()),("xl/_rels/workbook.xml.rels","<Relationships><Relationship Id=\"r1\" Target=\"worksheets/sheet1.xml\" Type=\"worksheet\"/></Relationships>".into())] {
        z.start_file(name,SimpleFileOptions::default()).unwrap();z.write_all(data.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}
