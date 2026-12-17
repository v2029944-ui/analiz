use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Selection {
    Names(Vec<String>),
    Exclusion {
        #[serde(rename = "excludeGroups")]
        groups: Vec<String>,
    },
}

pub(crate) fn normalize_group_keys(mut keys: Vec<String>) -> Result<Vec<String>, String> {
    if keys.len() > 50
        || keys.iter().any(|key| {
            key.strip_prefix("group:")
                .is_none_or(|id| id.trim().is_empty() || id.len() > 128)
        })
    {
        return Err("Exclude at most 50 groups by key".into());
    }
    keys.sort_unstable();
    keys.dedup();
    Ok(keys)
}

pub(crate) fn normalize_selection(
    name: Option<String>,
    selection: Option<Selection>,
) -> Result<(Vec<String>, Vec<String>), String> {
    match selection {
        Some(Selection::Exclusion { groups }) => {
            if name.is_some() {
                return Err("Specify selected_name or selected_names".into());
            }
            Ok((Vec::new(), normalize_group_keys(groups)?))
        }
        Some(Selection::Names(names)) => Ok((normalize(name, Some(names))?, Vec::new())),
        None => Ok((normalize(name, None)?, Vec::new())),
    }
}

pub(crate) fn normalize(
    name: Option<String>,
    names: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    let mut names = match (name, names) {
        (Some(_), Some(_)) => return Err("Specify selected_name or selected_names".into()),
        (Some(name), None) => vec![name],
        (None, names) => names.unwrap_or_default(),
    };
    if names.len() > 50 {
        return Err("Select at most 50 group/work names".into());
    }
    if names.iter().any(|name| name.is_empty() || name.len() > 512) {
        return Err("Selected group/work names must contain 1..=512 bytes each".into());
    }
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::{normalize, normalize_selection, Selection};

    #[test]
    fn normalizes_exact_names_and_preserves_single_name_calls() {
        let names = vec!["z".into(), " Group ".into(), "a".into(), "z".into()];
        assert_eq!(normalize(None, Some(names)).unwrap(), [" Group ", "a", "z"]);
        assert_eq!(normalize(Some("*".into()), None).unwrap(), ["*"]);
        assert!(normalize(None, Some(vec![])).unwrap().is_empty());
        assert!(normalize(None, None).unwrap().is_empty());
    }

    #[test]
    fn validates_raw_count_and_utf8_byte_lengths() {
        assert!(normalize(None, Some(vec!["a".into(); 51])).is_err());
        assert!(normalize(None, Some(vec!["a".into(); 50])).is_ok());
        assert!(normalize(None, Some(vec![String::new()])).is_err());
        assert!(normalize(None, Some(vec!["я".repeat(256)])).is_ok());
        assert!(normalize(None, Some(vec!["я".repeat(257)])).is_err());
        assert!(normalize(Some("a".into()), Some(vec!["b".into()])).is_err());
    }

    #[test]
    fn selection_distinguishes_group_keys_from_explicit_names() {
        let payload = |json: &str| serde_json::from_str::<Selection>(json).unwrap();
        let (names, keys) = normalize_selection(None, Some(payload(r#"["group:a"]"#))).unwrap();
        assert_eq!(names, ["group:a"]);
        assert!(keys.is_empty());
        let exclusion = payload(r#"{"excludeGroups":["group:b","group:a","group:a"]}"#);
        assert_eq!(
            normalize_selection(None, Some(exclusion.clone()))
                .unwrap()
                .1,
            ["group:a", "group:b"]
        );
        assert!(normalize_selection(Some("work".into()), Some(exclusion)).is_err());
        assert!(
            normalize_selection(None, Some(payload(r#"{"excludeGroups":["work:a"]}"#))).is_err()
        );
        assert!(serde_json::from_str::<Selection>(r#"{"excludeGroups":[],"extra":true}"#).is_err());
    }
}
