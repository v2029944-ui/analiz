use super::*;
use serde_json::json;

fn parse(layout: serde_json::Value) -> Result<PartsWorkbook, String> {
    serde_json::from_value::<ImportForm>(json!({
        "kind": "day", "date": "", "organizations": ["А", "Б", "В", "Г"], "layout": layout
    }))
    .map_err(|error| error.to_string())?
    .resolve()
}

fn wide(text: &str, selected: serde_json::Value, year: &str) -> Result<WideOptions, String> {
    let result = parse(json!({"kind": "wide", "form": {
        "sheets": ["А", "Б", "А;Б", "А; 2; A", "Строка\n2", "\"Лист\"", "__proto__"],
        "selected": selected, "mapping": text, "year": year
    }}))?;
    let PartsWorkbook::Wide { options } = result else {
        panic!("wrong layout")
    };
    Ok(options)
}

#[test]
fn names_are_matched_as_a_whole_even_with_semicolons_quotes_or_newlines() {
    let options = wide("А;Б; 17; c; AB; F; G\r\n\"Строка\\n2\"; 2; A; B\n\"\\\"Лист\\\"\"; 8; D; E\n__proto__; 1; a; b",
        json!(null), "").unwrap();
    assert_eq!(options.mappings.len(), 4);
    let sheet = &options.mappings["А;Б"];
    assert_eq!(
        (sheet.header_row, sheet.work_col, sheet.first_day_col),
        (17, 3, 28)
    );
    assert_eq!(
        (sheet.total_count_col, sheet.total_amount_col),
        (Some(6), Some(7))
    );
    assert_eq!(options.mappings["Строка\n2"].header_row, 2);
    assert_eq!(options.mappings["\"Лист\""].work_col, 4);
    assert!(options.mappings.contains_key("__proto__"));
    assert!(!options.mappings.contains_key("А"));
    let ambiguous = wide("А; 2; A; B; D; E", json!(null), "").unwrap();
    assert_eq!(ambiguous.mappings["А"].total_amount_col, Some(5));
}

#[test]
fn incomplete_duplicate_or_deselected_mappings_never_become_automatic() {
    let selected = json!([{"name":"А","period":"dates"}]);
    for (line, message) in [
        ("А; 1; A; B; ; F", "итогового количества"),
        ("Б; 1; A; B", "Отметьте лист"),
        ("А; 1; A; B\nА; 1; C; D", "дважды"),
        ("Другой; 1; A; B", "имя листа"),
        ("А; 0; A; B", "заголовка"),
        ("А; 1; А; B", "буквы"),
        ("А; 1; ZZZ; B", "диапазона"),
    ] {
        assert!(
            wide(line, selected.clone(), "")
                .unwrap_err()
                .contains(message),
            "{line}"
        );
    }
    assert!(wide("", json!([]), "").is_err());
    assert!(wide("", json!(null), "1900.5").is_err());
}

#[test]
fn confirmed_quarters_require_a_year_and_only_selected_sheets_are_used() {
    let chosen = json!([{"name":"А;Б","period":"q2"},{"name":"Б","period":"year"}]);
    assert!(wide("", chosen.clone(), "").unwrap_err().contains("год"));
    let options = wide("", chosen, "2024").unwrap();
    assert_eq!(options.sheets, ["А;Б", "Б"]);
    assert_eq!(options.sequential_periods["А;Б"].quarter, Some(2));
    assert_eq!(options.sequential_periods["Б"].quarter, None);
    assert_eq!(options.sequential_periods["Б"].year, 2024);
    assert!(wide("", json!(null), "2024")
        .unwrap()
        .sequential_periods
        .is_empty());
}

#[test]
fn legacy_columns_and_manual_periods_survive_the_ipc_round_trip() {
    let input = json!({"kind":"week","date":"2024-02-05","organizations":["А","Б","В","Г"],
        "layout":{"kind":"legacy","form":{"sheet":"b.xml",
        "mappings":[{"header":"3","work":"d","count":"E","amount":"F"}],
        "periodDates":["2024-02-05","2024-02-19"]}}});
    let resolve = |value| {
        serde_json::from_value::<ImportForm>(value)
            .unwrap()
            .resolve()
    };
    let options = resolve(input.clone()).unwrap();
    let encoded = serde_json::to_value(options).unwrap();
    assert_eq!(encoded["options"]["periodDates"][1], "2024-02-19");
    assert_eq!(encoded["options"]["mappings"][0]["work_col"], 4);
    assert!(serde_json::from_value::<PartsWorkbook>(encoded).is_ok());
    for (field, value) in [("header", "60001"), ("count", "D"), ("amount", "ZZZ")] {
        let mut bad = input.clone();
        bad["layout"]["form"]["mappings"][0][field] = json!(value);
        assert!(resolve(bad).is_err());
    }
    let mut repeated = input;
    repeated["layout"]["form"]["mappings"]
        .as_array_mut()
        .unwrap()
        .push(json!({"header":"1","work":"A","count":"F","amount":"B"}));
    assert!(resolve(repeated).err().unwrap().contains("Столбец F"));
}

#[test]
fn editor_uses_the_same_leap_day_and_year_boundaries_as_import() {
    use analiz_import_core::default_period_dates as dates;
    assert_eq!(
        dates("day", "2024-02-28", 3).unwrap(),
        ["2024-02-28", "2024-02-29", "2024-03-01"]
    );
    assert_eq!(
        dates("week", "2023-12-25", 2).unwrap(),
        ["2023-12-25", "2024-01-01"]
    );
    assert_eq!(
        dates("month", "2024-12-01", 2).unwrap(),
        ["2024-12-01", "2025-01-01"]
    );
    assert!(dates("month", "2024-01-02", 1).is_err());
    assert!(dates("day", "2023-02-29", 1).is_err());
    assert!(dates("day", "9999-12-31", 2).is_err());
    assert!(dates("day", "2024-01-01", 685).is_err());
}
