use crate::{native_name_selection, storage::*};
use serde::Deserialize;
use tauri::AppHandle;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdvancedRequest {
    revision: i64,
    source: String,
    display_type: String,
    organizations: Vec<String>,
    selected_names: native_name_selection::Selection,
    query: ChangeQuery,
}
impl AdvancedRequest {
    pub(crate) fn with_scope<T, E: From<String>>(
        &self,
        store: &Storage,
        action: impl FnOnce(
            &Analytics<'_>,
            i64,
            &AnalysisScope,
            &ChangeQuery,
            Option<&str>,
        ) -> Result<T, E>,
    ) -> Result<T, E> {
        if self.organizations.is_empty() || self.organizations.len() > 100 {
            return Err("Select 1..=100 organizations".to_owned().into());
        }
        let display = self.display_type.as_str();
        let (kind, grouping) = match (self.source.as_str(), display) {
            ("daily", "day" | "week" | "month" | "year") => ("day", Some(display)),
            ("imported", "day" | "week" | "month") => (display, None),
            _ => return Err("Invalid source or calendar period".to_owned().into()),
        };
        let (names, excluded) =
            native_name_selection::normalize_selection(None, Some(self.selected_names.clone()))?;
        store.with_analysis_work_selection(
            self.revision,
            kind,
            &self.organizations,
            &names,
            &excluded,
            |analysis, scope| action(analysis, self.revision, scope, &self.query, grouping),
        )
    }

    /// Resolve an explicit F-32 source before opening the analysis snapshot.
    /// An omitted choice keeps the existing daily/legacy routing.
    pub(crate) fn with_selected_scope<T>(
        &self,
        store: &Storage,
        daily_data: Option<&DailyDataScope>,
        before: Option<&RangeQuery>,
        control: Option<&AnalysisReadControl>,
        action: impl FnOnce(
            &Analytics<'_>,
            i64,
            &AnalysisScope,
            &ChangeQuery,
            Option<&str>,
        ) -> Result<T, AnalysisReadError>,
    ) -> Result<T, AnalysisReadError> {
        let Some(daily_data) = daily_data else {
            return self.with_scope(store, |analysis, revision, scope, query, grouping| {
                action(
                    &analysis.with_read_control(control),
                    revision,
                    scope,
                    query,
                    grouping,
                )
            });
        };
        let display = self.display_type.as_str();
        if self.source != "daily" || !matches!(display, "day" | "week" | "month" | "year") {
            return Err("A named-source analysis requires a daily report scope".into());
        }
        let (names, excluded) =
            native_name_selection::normalize_selection(None, Some(self.selected_names.clone()))?;
        let current = self.range();
        let ranges = [&current, before.unwrap_or(&current)];
        let count = 1 + usize::from(before.is_some());
        store.with_daily_analysis_scope(
            DailyRead {
                revision: self.revision,
                data: daily_data,
                organizations: &self.organizations,
                ranges: &ranges[..count],
            },
            (&names, &excluded),
            control,
            |analysis, scope| action(analysis, self.revision, scope, &self.query, Some(display)),
        )
    }

    pub(crate) fn with_range_scope<T, E: From<String>>(
        &self,
        store: &Storage,
        action: impl FnOnce(
            &Analytics<'_>,
            i64,
            &AnalysisScope,
            &RangeQuery,
            Option<&str>,
        ) -> Result<T, E>,
    ) -> Result<T, E> {
        let range = self.range();
        self.with_scope(store, |analysis, revision, scope, _, grouping| {
            action(analysis, revision, scope, &range, grouping)
        })
    }

    pub(crate) fn with_comparison_scope<T>(
        &self,
        store: &Storage,
        before: RangeQuery,
        organization: Option<&str>,
        action: impl FnOnce(&Analytics<'_>, i64, &AnalysisScope, &ComparisonQuery) -> Result<T, String>,
    ) -> Result<T, String> {
        if organization.is_some_and(|org| !self.organizations.iter().any(|name| name == org)) {
            return Err("Selected organization is outside the analysis scope".into());
        }
        let query = ComparisonQuery {
            before,
            after: self.range(),
            percent: self.query.percent,
            min_count: self.query.min_count,
            min_amount: self.query.min_amount,
        };
        self.with_scope(store, |analysis, revision, scope, _, _| {
            action(analysis, revision, scope, &query)
        })
    }

    pub(crate) fn range(&self) -> RangeQuery {
        RangeQuery {
            from: self.query.from.clone(),
            to: self.query.to.clone(),
        }
    }
}

#[tauri::command]
pub async fn native_changes_page(
    app: AppHandle,
    request: AdvancedRequest,
    after: Option<ChangeCursor>,
    workspace_token: Option<String>,
) -> Result<AdvancedChangesPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                let store = routed_storage;
                request.with_scope(store, |analysis, revision, scope, query, grouping| {
                    analysis.advanced_changes_page(revision, scope, query, grouping, after.as_ref())
                })
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn native_changes_csv(
    app: AppHandle,
    request: AdvancedRequest,
    destination: String,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                let path = std::path::Path::new(&destination);
                if destination.len() > 32767
                    || !path.is_absolute()
                    || !path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
                {
                    return Err("Choose an absolute CSV file path".into());
                }
                let store = routed_storage;
                request.with_scope(store, |analysis, revision, scope, query, grouping| {
                    analysis.advanced_changes_csv(revision, scope, query, grouping, path)
                })
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn native_pattern_page(
    app: AppHandle,
    request: AdvancedRequest,
    mode: String,
    window_size: i32,
    after: Option<String>,
    workspace_token: Option<String>,
) -> Result<PatternPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                let store = routed_storage;
                request.with_scope(store, |analysis, revision, scope, query, grouping| {
                    analysis.advanced_patterns(
                        PatternQuery {
                            revision,
                            scope,
                            selection: query,
                            grouping,
                            mode: &mode,
                            window: window_size,
                        },
                        after.as_deref(),
                    )
                })
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
command_args!(CompositionPageArgs {
    request: AdvancedRequest => "request",
    before: RangeQuery => "before",
    mode: String => "mode",
    metric: String => "metric",
    after: Option<ContributionCursor> => "after",
    structure_limit: Option<usize> => "structureLimit",
    page_index: Option<usize> => "pageIndex",
    daily_data: Option<DailyDataScope> => "dailyData",
});

#[tauri::command]
pub async fn native_composition_page(
    app: AppHandle,
    args: CompositionPageArgs,
    workspace_token: Option<String>,
) -> Result<serde_json::Value, String> {
    let CompositionPageArgs {
        request,
        before,
        mode,
        metric,
        after,
        structure_limit,
        page_index,
        daily_data,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if page_index.is_some() && after.is_some() {
                    return Err("Do not combine a cursor and a page index".into());
                }
                request
                    .with_selected_scope(
                        routed_storage,
                        daily_data.as_ref(),
                        Some(&before),
                        None,
                        |analysis, revision, scope, selection, grouping| {
                            let query = CompositionQuery {
                                revision,
                                scope,
                                selection,
                                grouping,
                                before: &before,
                                mode: &mode,
                                metric: &metric,
                            };
                            let limit = structure_limit.unwrap_or(12);
                            Ok(match page_index {
                                Some(index) => {
                                    analysis.advanced_composition_at_page(query, limit, index)?
                                }
                                None => analysis.advanced_composition_limit(
                                    query,
                                    after.as_ref(),
                                    limit,
                                )?,
                            })
                        },
                    )
                    .map_err(Into::into)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn advanced_ipc_deserializes_the_desktop_request_shape() {
        let raw = json!({
            "revision":7,"source":"daily","displayType":"day","organizations":["A"],"selectedNames":[],
            "query":{"method":"range","from":"2024-01-02","to":"2024-01-02","percent":0,"min_count":0,"min_amount":0}
        });
        let request: AdvancedRequest = from_value(raw.clone()).unwrap();
        assert_eq!(request.revision, 7);
        assert_eq!(request.query.min_amount, 0.);
        assert!(
            matches!(request.selected_names, native_name_selection::Selection::Names(names) if names.is_empty())
        );
        let mut unknown = raw.clone();
        unknown["selectedName"] = json!("ignored filter");
        assert!(from_value::<AdvancedRequest>(unknown).is_err());
        let mut invalid = raw;
        invalid["revision"] = json!("7");
        assert!(from_value::<AdvancedRequest>(invalid).is_err());
    }
}
