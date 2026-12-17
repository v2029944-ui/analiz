//! Read the merged Tauri profile once, before touching a database or loading the updater.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DataModel {
    Legacy,
    PartsOnly,
}

impl DataModel {
    pub(crate) fn from_config(config: &tauri::Config) -> Result<Self, &'static str> {
        let value = config
            .plugins
            .0
            .get("analiz")
            .and_then(|settings| settings.get("dataModel"))
            .and_then(|value| value.as_str());
        let model = match value {
            Some("legacy") => Self::Legacy,
            Some("parts-only") => Self::PartsOnly,
            _ => return Err("Missing or invalid plugins.analiz.dataModel"),
        };
        // Reject mixed profiles instead of silently opening the other installation.
        match (model, config.identifier.as_str()) {
            (Self::Legacy, "local.analiz.rabot.tauri")
            | (Self::PartsOnly, "local.analiz.rabot.tauri.preview.ab") => Ok(model),
            _ => Err("dataModel conflicts with the Windows application identifier"),
        }
    }

    pub(crate) fn parts_only(self) -> bool {
        self == Self::PartsOnly
    }

    pub(crate) fn updater_key(self) -> &'static str {
        match self {
            Self::Legacy => option_env!("ANALIZ_UPDATER_PUBLIC_KEY"),
            Self::PartsOnly => option_env!("ANALIZ_PREVIEW_UPDATER_PUBLIC_KEY"),
        }
        .unwrap_or("")
        .trim()
    }
}

#[cfg(test)]
mod tests {
    fn configs() -> [tauri::Config; 2] {
        [
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap(),
            serde_json::from_str(include_str!("../tauri.preview.conf.json")).unwrap(),
        ]
    }

    #[test]
    fn both_app_configs_declare_their_own_data_model() {
        for (config, model) in configs().into_iter().zip(["legacy", "parts-only"]) {
            let value = config
                .plugins
                .0
                .get("analiz")
                .and_then(|plugin| plugin.get("dataModel"))
                .and_then(|value| value.as_str());
            assert_eq!(value, Some(model), "{}", config.identifier);
        }
    }

    #[test]
    fn changing_version_does_not_switch_profiles() {
        let [mut legacy, mut preview] = configs();
        for version in ["1.13.23", "2.0.0-preview.4", "3.0.0"] {
            legacy.version = Some(version.into());
            preview.version = Some(version.into());
            assert!(!super::DataModel::from_config(&legacy).unwrap().parts_only());
            assert!(super::DataModel::from_config(&preview)
                .unwrap()
                .parts_only());
        }
    }

    #[test]
    fn absent_unknown_and_mixed_profiles_are_rejected() {
        let [mut legacy, preview] = configs();
        legacy.plugins.0.remove("analiz");
        assert!(super::DataModel::from_config(&legacy).is_err());
        for value in [
            serde_json::json!("other"),
            serde_json::json!(2),
            serde_json::json!(null),
        ] {
            legacy
                .plugins
                .0
                .insert("analiz".into(), serde_json::json!({"dataModel": value}));
            assert!(super::DataModel::from_config(&legacy).is_err());
        }
        legacy.plugins = preview.plugins;
        assert!(super::DataModel::from_config(&legacy).is_err());
    }
}
