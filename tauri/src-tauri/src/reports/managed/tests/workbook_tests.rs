use super::super::{Column, Layout};
use super::read;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipWriter};

const HEAD: &str = r#"<row r="2"><c r="A2" t="inlineStr"><is><t>Подразделение</t></is></c>
<c r="C2" t="inlineStr"><is><t>Работа</t></is></c>
<c r="D2" t="inlineStr"><is><t>Сумма</t></is></c>
<c r="AA2" t="inlineStr"><is><t>Часы</t></is></c></row>"#;
const ROW: &str = r#"<row r="4"><c r="A4" t="s"><v>0</v></c>
<c r="C4" t="inlineStr"><is><t xml:space="preserve">  Монтаж / узел
замена  </t></is></c><c r="AA4"><v>0</v></c></row>"#;

fn layout() -> Layout {
    Layout {
        sheet: "xl/worksheets/sheet1.xml".into(),
        header: 2,
        start: 4,
        columns: [(1, "Подразделение"), (3, "Работа"), (27, "Часы"), (4, "Сумма")]
            .into_iter()
            .map(|(index, name)| Column { index, title: name.into() })
            .collect(),
    }
}

fn fixture(dir: &Path, cells: &str, extra: &str, alias: bool) -> File {
    let path = dir.join("synthetic.xlsx");
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    let alias = if alias { r#"<sheet name="Другой" r:id="s"/>"# } else { "" };
    let workbook = format!(
        r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Лист" r:id="s"/>{alias}</sheets></workbook>"#
    );
    let sheet = format!("<worksheet><sheetData>{cells}</sheetData>{extra}</worksheet>");
    for (name, xml) in [
        ("xl/workbook.xml", workbook.as_str()),
        ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="s" Type="worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/sharedStrings.xml", "<sst><si><t>Цех 1</t></si></sst>"),
        ("xl/worksheets/sheet1.xml", &sheet),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    drop(zip.finish().unwrap());
    File::open(path).unwrap()
}

#[test]
fn literal_work_missing_zero_and_declared_order_survive_the_file_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cells = format!(
        r#"{HEAD}<row r="3"><c r="D3"><f>1+1</f></c></row>{ROW}
        <row r="5"><c r="B5"><f>1+2</f></c></row>
        <row r="99"><c r="A99" t="s"><v>0</v></c><c r="C99" t="str"><v>Работа 2</v></c>
        <c r="D99" t="inlineStr"><is><t>-2,75</t></is></c><c r="AA99" t="n"><v>1.25e2</v></c></row>"#
    );
    let mut file = fixture(root, &cells, "", false);
    file.seek(SeekFrom::Start(7)).unwrap();
    let original = fs::read(root.join("synthetic.xlsx")).unwrap();
    let guard = root.join("import-unrelated");
    fs::write(&guard, b"unchanged").unwrap();
    let result = read(&file, root, &layout()).unwrap();
    assert_eq!(result.digest, format!("{:x}", Sha256::digest(&original)));
    assert_eq!(result.rows.len(), 2);
    let first = &result.rows[0];
    assert_eq!(first.line, 4);
    assert_eq!(first.division, "Цех 1");
    assert_eq!(first.work, "  Монтаж / узел\nзамена  ");
    assert_eq!(first.values, [Some(0.0), None]);
    assert_eq!(result.rows[1].line, 99);
    assert_eq!(result.rows[1].values, [Some(125.0), Some(-2.75)]);
    assert_eq!(read(&file, root, &layout()).unwrap().digest, result.digest);
    assert_eq!(file.stream_position().unwrap(), 7);
    assert_eq!(fs::read(root.join("synthetic.xlsx")).unwrap(), original);
    assert_eq!(fs::read(guard).unwrap(), b"unchanged");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    drop(file);
    let source = fixture(root, &cells.replace("-2,75", "2,5"), "", false);
    let changed = read(&source, root, &layout()).unwrap();
    assert_ne!(changed.digest, result.digest);
    assert_eq!(changed.rows[1].values, [Some(125.0), Some(2.5)]);
}

#[test]
fn ambiguous_or_incorrect_coordinates_and_headers_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cells = format!("{HEAD}{ROW}");
    let file = fixture(root, &cells, "", false);
    for mutate in [
        |l: &mut Layout| l.header = 0,
        |l: &mut Layout| l.start = l.header,
        |l: &mut Layout| l.sheet = "xl/worksheets/missing.xml".into(),
        |l: &mut Layout| l.columns[0].index = 0,
        |l: &mut Layout| l.columns[2].index = l.columns[3].index,
        |l: &mut Layout| l.columns[3].title = "Часы".into(),
        |l: &mut Layout| l.columns[2].title = "Иное".into(),
        |l: &mut Layout| l.columns.truncate(2),
    ] {
        let mut current = layout();
        mutate(&mut current);
        assert!(read(&file, root, &current).is_err());
    }
    drop(file);
    for (body, extra, alias) in [
        (cells.clone(), "", true),
        (cells.clone(), r#"<mergeCells><mergeCell ref="C4:D4"/></mergeCells>"#, false),
        (cells.clone(), r#"<mergeCells><mergeCell ref="A1:A2"/></mergeCells>"#, false),
        (cells.replace("AA2", "AB2"), "", false),
        (cells.replace("<c r=\"AA2\"", "<c r=\"B2\" t=\"str\"><v>часы</v></c><c r=\"AA2\""), "", false),
        (cells.replace("C4", "C04"), "", false),
        (cells.replace("D2", "A2"), "", false),
        (ROW.into(), "", false),
        (HEAD.into(), "", false),
    ] {
        let source = fixture(root, &body, extra, alias);
        assert!(read(&source, root, &layout()).is_err(), "{body} {extra} {alias}");
    }
}

#[test]
fn nonzero_numbers_must_not_underflow_to_zero() {
    let dir = tempfile::tempdir().unwrap();
    for number in ["1e-800", "-2e-9999", "0e-800"] {
        let body = format!("{HEAD}{ROW}").replace(
            r#"r="AA4"><v>0"#,
            &format!(r#"r="AA4"><v>{number}"#),
        );
        let source = fixture(dir.path(), &body, "", false);
        let result = read(&source, dir.path(), &layout());
        if number == "0e-800" {
            assert_eq!(result.unwrap().rows[0].values[0], Some(0.0));
        } else {
            assert!(result.is_err(), "nonzero quantity silently rounded to zero");
        }
    }
}

#[test]
fn thirty_two_numeric_columns_cross_page_boundaries_in_profile_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut layout = layout();
    layout.columns.truncate(2);
    let mut sheet = String::from(
        r#"<row r="2"><c r="A2" t="str"><v>Подразделение</v></c><c r="C2" t="str"><v>Работа</v></c>"#,
    );
    let mut addresses = Vec::new();
    for col in 4u8..=35 {
        let mut name = String::new();
        if col > 26 {
            name.push('A');
        }
        name.push(char::from(b'A' + (col - 1) % 26));
        let title = format!("Поле {col}");
        sheet.push_str(&format!(r#"<c r="{name}2" t="str"><v>{title}</v></c>"#));
        layout.columns.push(Column { index: u32::from(col), title });
        addresses.push(name);
    }
    layout.columns[2..].reverse();
    sheet.push_str("</row>");
    for row in 4..=8 {
        sheet.push_str(&format!(
            r#"<row r="{row}"><c r="A{row}" t="s"><v>0</v></c><c r="C{row}" t="str"><v>X</v></c>"#
        ));
        for (i, col) in addresses.iter().enumerate() {
            sheet.push_str(&format!(r#"<c r="{col}{row}"><v>{i}</v></c>"#));
        }
        sheet.push_str("</row>");
    }
    let file = fixture(dir.path(), &sheet, "", false);
    let data = read(&file, dir.path(), &layout).unwrap();
    let expected: Vec<_> = (0..32).rev().map(|i| Some(f64::from(i))).collect();
    assert_eq!(data.rows.len(), 5);
    for row in data.rows {
        assert_eq!(row.values, expected);
    }
    layout.columns.push(Column { index: 36, title: "Лишнее".into() });
    assert!(read(&file, dir.path(), &layout).is_err());
}

#[test]
fn cached_formulas_excel_errors_and_non_finite_values_are_not_data() {
    let dir = tempfile::tempdir().unwrap();
    let cells = format!("{HEAD}{ROW}");
    for body in [
        cells.replace("<v>0</v>", "<f>3-3</f><v>0</v>"),
        cells.replace(r#"<c r="AA4"><v>0</v>"#, r#"<c r="AA4"><f/>"#),
        cells.replace("<is><t>Работа", "<f>bad</f><is><t>Работа"),
        cells.replace("Монтаж", "Монтаж</t></is><f>cached</f><is><t>"),
        cells.replace(r#"r="AA4""#, r#"r="AA4" t="e""#),
        cells.replace(r#"r="AA4""#, r#"r="AA4" t="b""#),
        cells.replace(r#"r="AA4""#, r#"r="AA4" t="d""#),
        cells.replace(r#"r="AA4"><v>0"#, r#"r="AA4"><v>NaN"#),
        cells.replace(r#"r="AA4"><v>0"#, r#"r="AA4"><v>1e400"#),
        cells.replace(r#"r="AA4"><v>0"#, r#"r="AA4"><v>1,2.3"#),
        cells.replace("  Монтаж / узел\nзамена  ", "   "),
    ] {
        let source = fixture(dir.path(), &body, "", false);
        let error = read(&source, dir.path(), &layout()).err().expect("bad cell accepted");
        assert!(!error.contains("synthetic.xlsx") && !error.contains('\\'));
    }
}

#[test]
fn limit_is_counted_on_mapped_data_not_sparse_coordinates() {
    let dir = tempfile::tempdir().unwrap();
    let mut cells = HEAD.to_owned();
    for row in 10_001..=20_001 {
        cells.push_str(&format!(
            r#"<row r="{row}"><c r="A{row}" t="s"><v>0</v></c><c r="C{row}" t="str"><v>X</v></c></row>"#
        ));
        if row >= 19_999 {
            let file = fixture(dir.path(), &cells, "", false);
            let result = read(&file, dir.path(), &layout());
            if row <= 20_000 {
                let result = result.unwrap();
                assert_eq!(result.rows.len(), row - 10_000);
                assert_eq!(result.rows.last().unwrap().values, [None, None]);
            } else {
                assert!(result.is_err());
            }
        }
    }
}
