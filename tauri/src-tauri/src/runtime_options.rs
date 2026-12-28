//! Read the merged Tauri profile once, before touching a database or loading the updater.
use sha2::{Digest, Sha256};

const PREVIEW_FEED: &str = "https://github.com/v2029944-ui/analiz/releases/download/tauri-preview-updates-v2/tauri-preview.json";
const OLD_PIN: &str = "03d3be0bbfb64dc49abbc4c04c7e54f89d6abfadeb2e381b58559571c37cb8cc";

// Keep unsigned local builds usable, but never configure the updater from an
// unreviewed variable, the previous Preview pin or the stable release profile.
fn preview_key<'a>(key: &'a str, pin: &str) -> &'a str {
    let key = key.trim();
    if !key.is_empty() && pin != OLD_PIN && format!("{:x}", Sha256::digest(key)) == pin {
        key
    } else {
        ""
    }
}

pub(crate) fn preview_asset(current: &str, next: &str, url: &str) -> bool {
    let ordinal = |v: &str| {
        let suffix = v.strip_prefix("2.0.0-preview.")?;
        let n = suffix.parse::<u32>().ok()?;
        (n >= 15 && suffix == n.to_string()).then_some(n)
    };
    matches!((ordinal(current), ordinal(next)), (Some(from), Some(to)) if to > from)
        && url == format!("https://github.com/v2029944-ui/analiz/releases/download/tauri-preview-v{next}/Analiz-rabot-Preview-Windows-x64-setup.exe")
}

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
        if model == Self::PartsOnly {
            let updater = config
                .plugins
                .0
                .get("updater")
                .ok_or("Missing Preview updater")?;
            if updater["requireSignedVersion"] != true
                || updater["endpoints"] != serde_json::json!([PREVIEW_FEED])
            {
                return Err("Unexpected Preview update channel or signature policy");
            }
        }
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
            Self::Legacy => option_env!("ANALIZ_UPDATER_PUBLIC_KEY").unwrap_or("").trim(),
            Self::PartsOnly => preview_key(
                option_env!("ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY").unwrap_or(""),
                include_str!("../preview-v2.sha256").trim(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview_tauri_verifies_rotated_signatures_offline() {
        use tauri::test::{mock_builder, mock_context, noop_assets};
        use tauri_plugin_updater::UpdaterExt;

        let vectors = std::process::Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../tests/fixtures/preview-rotation.cjs"
            ))
            .output()
            .unwrap();
        assert!(
            vectors.status.success(),
            "{}",
            String::from_utf8_lossy(&vectors.stderr)
        );
        let cases: serde_json::Value = serde_json::from_slice(&vectors.stdout).unwrap();
        let verify = |current: &str, key: &str, sample: &str, bytes: &[u8]| {
            let mut context = mock_context(noop_assets());
            context.package_info_mut().version = current.parse().unwrap();
            let mut config = configs()[1].plugins.clone();
            config.0.get_mut("updater").unwrap()["pubkey"] = "".into();
            context.config_mut().plugins = config;
            let app = mock_builder()
                .plugin(crate::guarded_updater::GuardedUpdater::new(
                    cases[key].as_str().unwrap(),
                ))
                .build(context)
                .unwrap();
            let updater = app
                .updater_builder()
                .target("windows-x86_64")
                .build()
                .unwrap();
            // Same target, same payload and key ID. Only the signing key changes.
            let update = updater
                .restore_update(cases[sample]["document"].clone())
                .unwrap()
                .unwrap();
            update.verify(bytes)
        };
        let manual = cases["manual"]["body"].as_str().unwrap().as_bytes();
        let next = cases["upgrade"]["body"].as_str().unwrap().as_bytes();
        let old = "2.0.0-preview.13";
        let bridge = "2.0.0-preview.15";
        assert!(verify(old, "oldKey", "manual", manual).is_err());
        verify(old, "newKey", "manual", manual).unwrap();
        verify(bridge, "newKey", "upgrade", next).unwrap();
        assert!(verify(bridge, "newKey", "other", next).is_err());
        assert!(verify(bridge, "newKey", "upgrade", b"changed").is_err());
        assert!(matches!(
            verify(bridge, "newKey", "mismatch", next),
            Err(tauri_plugin_updater::Error::SignedVersionMismatch { .. })
        ));
        assert!(matches!(
            verify(bridge, "newKey", "unbound", next),
            Err(tauri_plugin_updater::Error::MissingSignedVersion)
        ));
    }

    #[test]
    fn preview_requires_an_independent_pin_and_a_newer_versioned_asset() {
        use super::*;
        let pin = format!("{:x}", Sha256::digest("synthetic-public"));
        assert_eq!(preview_key("synthetic-public", &pin), "synthetic-public");
        for bad in ["", OLD_PIN, "PENDING_INDEPENDENT_APPROVAL"] {
            assert!(preview_key("synthetic-public", bad).is_empty());
        }
        assert!(preview_key("other", &pin).is_empty());
        let url = "https://github.com/v2029944-ui/analiz/releases/download/tauri-preview-v2.0.0-preview.16/Analiz-rabot-Preview-Windows-x64-setup.exe";
        let bridge = "2.0.0-preview.15";
        let next = "2.0.0-preview.16";
        assert!(preview_asset(bridge, next, url));
        assert!(!preview_asset("2.0.0-preview.13", next, url));
        assert!(!preview_asset(next, next, url));
        assert!(!preview_asset(bridge, "2.0.0", url));
        assert!(!preview_asset(bridge, next, &url.replace("/analiz/", "/other/")));
        assert!(!preview_asset(bridge, next, &url.replace(".16/", ".15/")));
    }

    #[test]
    fn preview_rejects_fallback_feeds_and_unsigned_versions() {
        let [_, mut preview] = configs();
        let mut invalid = preview.clone();
        invalid.plugins.0.get_mut("updater").unwrap()["requireSignedVersion"] = false.into();
        assert!(super::DataModel::from_config(&invalid).is_err());
        preview.plugins.0.get_mut("updater").unwrap()["endpoints"] =
            serde_json::json!([super::PREVIEW_FEED, "https://example.invalid/fallback"]);
        assert!(super::DataModel::from_config(&preview).is_err());
    }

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
