//! Bounded SQLite analysis queries and index commands for the desktop bridge.
use crate::storage::{
    self, AnalysisCacheDiagnostics, AnalysisReadControl, AnalysisReadError, AnalysisScope,
    Analytics, ManagementJob, RangeQuery, RangeSummary, Storage,
};
use crate::{native_name_selection, NativeReportCursor};
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{ipc::JavaScriptChannelId, AppHandle, Listener, Manager, Webview};

pub(crate) async fn cancellable_read<T: Send + 'static>(
    app: AppHandle,
    webview: Webview,
    channel: Option<JavaScriptChannelId>,
    workspace_token: Option<String>,
    action: impl FnOnce(&Storage, Option<&AnalysisReadControl>) -> Result<T, AnalysisReadError>
        + Send
        + 'static,
) -> Result<T, AnalysisReadError> {
    cancellable_operation(app, webview, channel, workspace_token, true, action).await
}

pub(crate) async fn cancellable_operation<T: Send + 'static>(
    app: AppHandle,
    webview: Webview,
    channel: Option<JavaScriptChannelId>,
    workspace_token: Option<String>,
    cancel_after_completion: bool,
    action: impl FnOnce(&Storage, Option<&AnalysisReadControl>) -> Result<T, AnalysisReadError>
        + Send
        + 'static,
) -> Result<T, AnalysisReadError> {
    let channel = channel.map(|id| id.channel_on::<_, String>(webview));
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<storage::shared_runtime::Runtime>();
        let run = |control| {
            runtime.execute_cached_read(workspace_token.as_deref(), control, |store| {
                action(store, control)
            })
        };
        let Some(channel) = channel else {
            return run(None);
        };

        static NEXT_CONTROL: AtomicU64 = AtomicU64::new(0);
        let control = AnalysisReadControl::default();
        let stop = control.clone();
        let event = format!(
            "analysis-read-cancel-{}",
            NEXT_CONTROL.fetch_add(1, Ordering::Relaxed)
        );
        let listener = app.listen(event.clone(), move |_| stop.cancel());
        let result = channel
            .send(event)
            .map_err(|error| AnalysisReadError::Failed(error.to_string()))
            .and_then(|()| run(Some(&control)));
        app.unlisten(listener);
        if cancel_after_completion && control.is_cancelled() {
            return Err(AnalysisReadError::Cancelled);
        }
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn analysis_cache_diagnostics(
    app: AppHandle,
    workspace_token: Option<String>,
) -> Result<AnalysisCacheDiagnostics, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            storage::shared_runtime::Access::CachedRead,
            |store| Ok(store.analysis_cache_diagnostics()),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(serde::Serialize)]
pub(crate) struct NativeAnalysisProgress {
    processed: usize,
    next: Option<NativeReportCursor>,
    done: bool,
}

#[tauri::command]
pub async fn native_analysis_index_page(
    app: tauri::AppHandle,
    revision: i64,
    report_type: String,
    after: Option<NativeReportCursor>,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<NativeAnalysisProgress, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedIndex,
            |routed_storage| {
                if !matches!(report_type.as_str(), "day" | "week" | "month") {
                    return Err("Unknown analysis report type".into());
                }
                if !(1..=storage::MAX_PAGE_ROWS).contains(&limit) {
                    return Err("Analysis indexing batch must contain 1..=500 reports".into());
                }
                let store = routed_storage;
                let headers = store.index_unified_startup_page(
                    revision,
                    report_type,
                    after
                        .as_ref()
                        .map(|cursor| (cursor.start.as_str(), cursor.id.as_str())),
                    limit,
                    &ManagementJob::new(),
                )?;
                let done = headers.len() < limit;
                let next = if done {
                    None
                } else {
                    headers.last().map(|item| NativeReportCursor {
                        start: item.period_start.clone(),
                        id: item.id.clone(),
                    })
                };
                Ok(NativeAnalysisProgress {
                    processed: headers.len(),
                    next,
                    done,
                })
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn native_analysis_index_type(
    app: AppHandle,
    webview: Webview,
    revision: i64,
    report_type: String,
    control: Option<JavaScriptChannelId>,
    workspace_token: Option<String>,
) -> Result<usize, String> {
    let channel = control.map(|id| id.channel_on::<_, String>(webview));
    tauri::async_runtime::spawn_blocking(move || {
        static NEXT_INDEX: AtomicU64 = AtomicU64::new(0);
        let job = std::sync::Arc::new(ManagementJob::new());
        let stop = job.clone();
        let event = format!(
            "analysis-index-cancel-{}",
            NEXT_INDEX.fetch_add(1, Ordering::Relaxed)
        );
        let listener = app.listen(event.clone(), move |_| {
            stop.cancel();
        });
        let result = (|| {
            if let Some(channel) = &channel {
                channel.send(event).map_err(|e| e.to_string())?;
            }
            crate::native_shared_runtime::execute(
                &app,
                workspace_token.as_deref(),
                storage::shared_runtime::Access::CachedIndex,
                |store| {
                    let mut sent = std::time::Instant::now();
                    store.index_unified_startup_type(revision, report_type, &job, |total| {
                        if let Some(channel) = &channel {
                            if sent.elapsed() >= std::time::Duration::from_millis(100) {
                                channel.send(total.to_string()).map_err(|e| e.to_string())?;
                                sent = std::time::Instant::now();
                            }
                        }
                        Ok(())
                    })
                },
            )
        })();
        app.unlisten(listener);
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn native_analysis_index_settings(
    app: tauri::AppHandle,
    revision: i64,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedIndex,
            |routed_storage| routed_storage.analysis_index_settings(revision),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

fn with_selected_work_names<T, E: From<String>>(
    store: &Storage,
    revision: i64,
    report_type: &str,
    organizations: &[String],
    name: Option<String>,
    names: Option<native_name_selection::Selection>,
    action: impl FnOnce(&Analytics<'_>, &AnalysisScope) -> Result<T, E>,
) -> Result<T, E> {
    let (names, excluded) = native_name_selection::normalize_selection(name, names)?;
    store.with_analysis_work_selection(
        revision,
        report_type,
        organizations,
        &names,
        &excluded,
        action,
    )
}

#[tauri::command]
pub async fn native_analysis_name_options(
    app: tauri::AppHandle,
    revision: i64,
    search: String,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<storage::AnalysisNameOptions, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| routed_storage.analysis_name_options(revision, &search, limit),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

command_args!(AnalysisRangeArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
});

#[tauri::command]
pub async fn native_analysis_range(
    app: AppHandle,
    webview: Webview,
    args: AnalysisRangeArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<RangeSummary, AnalysisReadError> {
    let AnalysisRangeArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        selected_name,
        selected_names,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |routed_storage, control| {
            if !matches!(report_type.as_str(), "day" | "week" | "month") {
                return Err("Unknown analysis report type".into());
            }
            if organizations.is_empty() || organizations.len() > 100 {
                return Err("Select 1..=100 organizations for analysis".into());
            }
            // A request spanning thousands of years would create millions of SQL
            // period rows. Explicitly bound native UI work; D2 still validates
            // period alignment and the underlying report completeness.
            let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                .map_err(|_| "Invalid analysis start date".to_string())?;
            let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                .map_err(|_| "Invalid analysis end date".to_string())?;
            if last < first || (last - first).num_days() > 3660 {
                return Err("Analysis range must not exceed ten years".into());
            }
            with_selected_work_names(
                routed_storage,
                revision,
                &report_type,
                &organizations,
                selected_name,
                selected_names,
                |analysis, scope| {
                    analysis.with_read_control(control).analysis_range_summary(
                        revision,
                        scope,
                        &RangeQuery { from, to },
                    )
                },
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_analysis_summary(
    app: AppHandle,
    webview: Webview,
    request: storage::DailySummaryRequest,
    selected_names: Option<native_name_selection::Selection>,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::DailySummary, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            let (names, excluded) =
                native_name_selection::normalize_selection(None, selected_names)?;
            store.analysis_daily_summary(&request, &names, &excluded, control)
        },
    )
    .await
}

command_args!(DailyStructureArgs {
    request: storage::DailySummaryRequest => "request",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    metric: String => "metric",
    structure_limit: usize => "structureLimit",
});

#[tauri::command]
pub async fn native_daily_structure(
    app: AppHandle,
    webview: Webview,
    args: DailyStructureArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<serde_json::Value, AnalysisReadError> {
    let DailyStructureArgs {
        request,
        selected_names,
        metric,
        structure_limit,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            let (names, excluded) =
                native_name_selection::normalize_selection(None, selected_names)?;
            store.analysis_daily_structure(
                &request,
                (&names, &excluded),
                &metric,
                structure_limit,
                control,
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_analysis_compare(
    app: AppHandle,
    webview: Webview,
    request: storage::DailySummaryRequest,
    selected_names: Option<native_name_selection::Selection>,
    include_work_leaders: Option<bool>,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::ComparisonDashboard, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            let (names, excluded) =
                native_name_selection::normalize_selection(None, selected_names)?;
            store.analysis_daily_comparison(
                &request,
                (&names, &excluded),
                include_work_leaders.unwrap_or(false),
                control,
            )
        },
    )
    .await
}

command_args!(DailyAnalysisCompareWindowArgs {
    request: storage::DailySummaryRequest => "request",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    organization: Option<String> => "organization",
    page_index: usize => "pageIndex",
    limit: usize => "limit",
});

#[tauri::command]
pub async fn native_daily_analysis_compare_window(
    app: AppHandle,
    webview: Webview,
    args: DailyAnalysisCompareWindowArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::SqlPage<storage::ComparisonValue>, AnalysisReadError> {
    let DailyAnalysisCompareWindowArgs {
        request,
        selected_names,
        organization,
        page_index,
        limit,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            let (names, excluded) =
                native_name_selection::normalize_selection(None, selected_names)?;
            store.analysis_daily_comparison_window(
                &request,
                (&names, &excluded),
                organization.as_deref(),
                page_index,
                limit,
                control,
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_analysis_trends(
    app: AppHandle,
    webview: Webview,
    request: storage::DailyTrendRequest,
    selected_names: Option<native_name_selection::Selection>,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::DailyTrendResult, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            let (names, excluded) =
                native_name_selection::normalize_selection(None, selected_names)?;
            store.analysis_daily_trends(&request, (&names, &excluded), control)
        },
    )
    .await
}

command_args!(AnalysisTimelineArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    grouping: Option<String> => "grouping",
});

#[tauri::command]
pub async fn native_analysis_timeline(
    app: tauri::AppHandle,
    args: AnalysisTimelineArgs,
    workspace_token: Option<String>,
) -> Result<storage::TimelineSummary, String> {
    let AnalysisTimelineArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        selected_name,
        selected_names,
        grouping,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if !matches!(report_type.as_str(), "day" | "week" | "month") {
                    return Err("Unknown analysis report type".into());
                }
                if organizations.is_empty() || organizations.len() > 100 {
                    return Err("Select 1..=100 organizations for analysis".into());
                }
                let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Analysis range must not exceed ten years".into());
                }
                with_selected_work_names(
                    routed_storage,
                    revision,
                    &report_type,
                    &organizations,
                    selected_name,
                    selected_names,
                    |analysis, scope| {
                        analysis
                            .analysis_timeline_grouped(
                                revision,
                                scope,
                                &RangeQuery { from, to },
                                grouping.as_deref(),
                            )
                            .map_err(Into::into)
                    },
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn native_analysis_organization_trends(
    app: tauri::AppHandle,
    args: AnalysisTimelineArgs,
    workspace_token: Option<String>,
) -> Result<storage::OrganizationTrends, String> {
    let AnalysisTimelineArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        selected_name,
        selected_names,
        grouping,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if !matches!(report_type.as_str(), "day" | "week" | "month") {
                    return Err("Unknown analysis report type".into());
                }
                if organizations.is_empty() || organizations.len() > 100 {
                    return Err("Select 1..=100 organizations for analysis".into());
                }
                let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Analysis range must not exceed ten years".into());
                }
                with_selected_work_names(
                    routed_storage,
                    revision,
                    &report_type,
                    &organizations,
                    selected_name,
                    selected_names,
                    |analysis, scope| {
                        analysis
                            .analysis_organization_trends_grouped(
                                revision,
                                scope,
                                &RangeQuery { from, to },
                                grouping.as_deref(),
                            )
                            .map_err(Into::into)
                    },
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn native_period_span(
    request: storage::PeriodSpanRequest,
) -> Result<storage::PeriodSpan, String> {
    request.resolve()
}

#[tauri::command]
pub async fn native_filter_periods(
    request: storage::FilterPeriodRequest,
) -> Result<storage::FilterPeriods, String> {
    request.resolve()
}

#[tauri::command]
pub async fn native_dynamics_grid(
    request: storage::DynamicsGridRequest,
) -> Result<storage::DynamicsGrid, String> {
    request.resolve()
}

#[tauri::command]
pub async fn native_report_year(
    app: AppHandle,
    webview: Webview,
    request: storage::CalendarRequest,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::ReportYear, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| store.analysis_report_year(&request, control),
    )
    .await
}

#[tauri::command]
pub async fn native_daily_bounds(
    app: AppHandle,
    webview: Webview,
    request: storage::DailyBoundsRequest,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::DailyBounds, AnalysisReadError> {
    let handle = app.clone();
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            handle
                .state::<storage::AppRestoreLock>()
                .check_personal_daily_filters(store)?;
            store.analysis_daily_bounds(&request, control)
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_filter_context(
    app: AppHandle,
    webview: Webview,
    request: storage::DailyFilterContextRequest,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::DailyFilterContext, AnalysisReadError> {
    let handle = app.clone();
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            handle
                .state::<storage::AppRestoreLock>()
                .check_personal_daily_filters(store)?;
            store.analysis_daily_filter_context(&request, control)
        },
    )
    .await
}

#[tauri::command]
pub async fn native_daily_source_rollup(
    app: AppHandle,
    webview: Webview,
    request: storage::DailySourceRollupRequest,
    selected_names: Option<native_name_selection::Selection>,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::DailyRollupPage, AnalysisReadError> {
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            let (names, excluded) =
                native_name_selection::normalize_selection(None, selected_names)?;
            store.analysis_daily_source_rollup(&request, (&names, &excluded), control)
        },
    )
    .await
}

command_args!(DailyRollupArgs {
    revision: i64 => "revision",
    from: String => "from",
    to: String => "to",
    granularity: String => "granularity",
    organizations: Vec<String> => "organizations",
    after: Option<String> => "after",
    limit: usize => "limit",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
});

#[tauri::command]
pub async fn native_daily_rollup(
    app: tauri::AppHandle,
    args: DailyRollupArgs,
    workspace_token: Option<String>,
) -> Result<storage::DailyRollupPage, String> {
    let DailyRollupArgs {
        revision,
        from,
        to,
        granularity,
        organizations,
        after,
        limit,
        selected_name,
        selected_names,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if organizations.is_empty() || organizations.len() > 100 {
                    return Err("Select 1..=100 organizations for daily rollups".into());
                }
                if !matches!(granularity.as_str(), "day" | "week" | "month" | "year") {
                    return Err("Unknown calendar period type".into());
                }
                if !(1..=60).contains(&limit) {
                    return Err("Calendar page size must be 1..=60".into());
                }
                let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                    .map_err(|_| "Invalid calendar start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .map_err(|_| "Invalid calendar end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Calendar date range must not exceed ten years".into());
                }
                with_selected_work_names(
                    routed_storage,
                    revision,
                    "day",
                    &organizations,
                    selected_name,
                    selected_names,
                    |analysis, scope| {
                        analysis
                            .analysis_daily_rollup(
                                revision,
                                scope,
                                &RangeQuery { from, to },
                                &granularity,
                                after.as_deref(),
                                limit,
                            )
                            .map_err(Into::into)
                    },
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

command_args!(AnalysisCompareArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    before_from: String => "beforeFrom",
    before_to: String => "beforeTo",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    include_work_leaders: Option<bool> => "includeWorkLeaders",
});

#[tauri::command]
pub async fn native_analysis_compare(
    app: AppHandle,
    webview: Webview,
    args: AnalysisCompareArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<storage::ComparisonDashboard, AnalysisReadError> {
    let AnalysisCompareArgs {
        revision,
        report_type,
        before_from,
        before_to,
        from,
        to,
        organizations,
        selected_name,
        selected_names,
        include_work_leaders,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |routed_storage, control| {
            if !matches!(report_type.as_str(), "day" | "week" | "month") {
                return Err("Unknown analysis report type".into());
            }
            if organizations.is_empty() || organizations.len() > 100 {
                return Err("Select 1..=100 organizations for analysis".into());
            }
            for (start, end) in [(&before_from, &before_to), (&from, &to)] {
                let first = chrono::NaiveDate::parse_from_str(start, "%Y-%m-%d")
                    .map_err(|_| "Invalid comparison start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(end, "%Y-%m-%d")
                    .map_err(|_| "Invalid comparison end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Comparison range must not exceed ten years".into());
                }
            }
            with_selected_work_names(
                routed_storage,
                revision,
                &report_type,
                &organizations,
                selected_name,
                selected_names,
                |analysis, scope| {
                    analysis
                        .with_read_control(control)
                        .analysis_comparison_dashboard(
                            revision,
                            scope,
                            &storage::ComparisonQuery {
                                before: RangeQuery {
                                    from: before_from,
                                    to: before_to,
                                },
                                after: RangeQuery { from, to },
                                percent: 0.,
                                min_count: 0.,
                                min_amount: 0.,
                            },
                            include_work_leaders.unwrap_or(false),
                        )
                },
            )
        },
    )
    .await
}

command_args!(AnalysisWorkTimelineArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    organization: Option<String> => "organization",
    key: String => "key",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    grouping: Option<String> => "grouping",
});

#[tauri::command]
pub async fn native_analysis_work_timeline(
    app: tauri::AppHandle,
    webview: Webview,
    args: AnalysisWorkTimelineArgs,
    workspace_token: Option<String>,
) -> Result<storage::WorkTrendSummary, String> {
    let AnalysisWorkTimelineArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        organization,
        key,
        selected_name,
        selected_names,
        grouping,
    } = args;
    native_analysis_work_timelines(
        app,
        webview,
        AnalysisWorkTimelinesArgs {
            revision,
            report_type,
            from,
            to,
            organizations,
            organization,
            keys: vec![key],
            selected_name,
            selected_names,
            grouping,
        },
        workspace_token,
        None,
    )
    .await
    .map_err(|error| error.to_string())?
    .pop()
    .ok_or_else(|| "Work timeline is missing".into())
}

command_args!(AnalysisWorkTimelinesArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    organization: Option<String> => "organization",
    keys: Vec<String> => "keys",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    grouping: Option<String> => "grouping",
});

#[tauri::command]
pub async fn native_analysis_work_timelines(
    app: tauri::AppHandle,
    webview: Webview,
    args: AnalysisWorkTimelinesArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<Vec<storage::WorkTrendSummary>, AnalysisReadError> {
    let AnalysisWorkTimelinesArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        organization,
        keys,
        selected_name,
        selected_names,
        grouping,
    } = args;
    if !(1..=50).contains(&keys.len()) {
        return Err("Select 1..=50 works or groups for timelines"
            .to_owned()
            .into());
    }
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |routed_storage, control| {
            if !matches!(report_type.as_str(), "day" | "week" | "month") {
                return Err("Unknown analysis report type".into());
            }
            if organizations.is_empty() || organizations.len() > 100 {
                return Err("Select 1..=100 organizations for analysis".into());
            }
            if organization
                .as_deref()
                .is_some_and(|org| !organizations.iter().any(|o| o == org))
            {
                return Err("Selected organization is outside the analysis scope".into());
            }
            let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                .map_err(|_| "Invalid analysis start date".to_string())?;
            let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                .map_err(|_| "Invalid analysis end date".to_string())?;
            if last < first || (last - first).num_days() > 3660 {
                return Err("Analysis range must not exceed ten years".into());
            }
            with_selected_work_names(
                routed_storage,
                revision,
                &report_type,
                &organizations,
                selected_name,
                selected_names,
                |analysis, scope| {
                    analysis
                        .with_read_control(control)
                        .analysis_work_timelines_grouped(
                            revision,
                            scope,
                            &RangeQuery { from, to },
                            organization.as_deref(),
                            &keys,
                            grouping.as_deref(),
                        )
                },
            )
        },
    )
    .await
}

command_args!(AnalysisRankingArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    organization: Option<String> => "organization",
    metric: String => "metric",
    category: String => "category",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
    daily_data: Option<storage::DailyDataScope> => "dailyData",
});

#[tauri::command]
pub async fn native_analysis_ranking(
    app: tauri::AppHandle,
    args: AnalysisRankingArgs,
    workspace_token: Option<String>,
) -> Result<storage::RankingSummary, String> {
    let AnalysisRankingArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        organization,
        metric,
        category,
        selected_name,
        selected_names,
        daily_data,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if !matches!(report_type.as_str(), "day" | "week" | "month") {
                    return Err("Unknown analysis report type".into());
                }
                if organizations.is_empty() || organizations.len() > 100 {
                    return Err("Select 1..=100 organizations for analysis".into());
                }
                if organization
                    .as_deref()
                    .is_some_and(|o| !organizations.iter().any(|name| name == o))
                {
                    return Err("Selected organization is outside the analysis scope".into());
                }
                let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Analysis range must not exceed ten years".into());
                }
                let range = RangeQuery { from, to };
                let (names, excluded) =
                    native_name_selection::normalize_selection(selected_name, selected_names)?;
                let rank = |analysis: &Analytics<'_>, scope: &AnalysisScope| {
                    analysis.analysis_ranking(
                        revision,
                        scope,
                        &range,
                        organization.as_deref(),
                        &metric,
                        &category,
                    )
                };
                if let Some(data) = &daily_data {
                    if report_type != "day" {
                        return Err("Для выбора источника нужны дневные отчёты.".into());
                    }
                    return routed_storage
                        .with_daily_analysis_scope(
                            storage::DailyRead {
                                revision,
                                data,
                                organizations: &organizations,
                                ranges: &[&range],
                            },
                            (&names, &excluded),
                            None,
                            |analysis, scope| Ok(rank(analysis, scope)?),
                        )
                        .map_err(Into::into);
                }
                routed_storage.with_analysis_work_selection(
                    revision,
                    &report_type,
                    &organizations,
                    &names,
                    &excluded,
                    rank,
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn native_analysis_organizations(
    app: AppHandle,
    webview: Webview,
    args: AnalysisRangeArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<Vec<storage::OrganizationSummary>, AnalysisReadError> {
    let AnalysisRangeArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        selected_name,
        selected_names,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |routed_storage, control| {
            if !matches!(report_type.as_str(), "day" | "week" | "month") {
                return Err("Unknown analysis report type".into());
            }
            if organizations.is_empty() || organizations.len() > 100 {
                return Err("Select 1..=100 organizations for analysis".into());
            }
            let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                .map_err(|_| "Invalid analysis start date".to_string())?;
            let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                .map_err(|_| "Invalid analysis end date".to_string())?;
            if last < first || (last - first).num_days() > 3660 {
                return Err("Analysis range must not exceed ten years".into());
            }
            with_selected_work_names(
                routed_storage,
                revision,
                &report_type,
                &organizations,
                selected_name,
                selected_names,
                |analysis, scope| {
                    analysis
                        .with_read_control(control)
                        .analysis_organization_page(
                            revision,
                            scope,
                            &RangeQuery { from, to },
                            None,
                            100,
                        )
                },
            )
        },
    )
    .await
}

command_args!(AnalysisRangePageArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    organization: Option<String> => "organization",
    after: Option<String> => "after",
    limit: usize => "limit",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
});

#[tauri::command]
pub async fn native_analysis_range_page(
    app: tauri::AppHandle,
    args: AnalysisRangePageArgs,
    workspace_token: Option<String>,
) -> Result<Vec<storage::RangeValue>, String> {
    let AnalysisRangePageArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        organization,
        after,
        limit,
        selected_name,
        selected_names,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if !matches!(report_type.as_str(), "day" | "week" | "month") {
                    return Err("Unknown analysis report type".into());
                }
                if organizations.is_empty() || organizations.len() > 100 {
                    return Err("Select 1..=100 organizations for analysis".into());
                }
                if !(1..=50).contains(&limit) {
                    return Err("Detailed analysis page must contain 1..=50 rows".into());
                }
                if organization
                    .as_deref()
                    .is_some_and(|org| !organizations.iter().any(|x| x == org))
                {
                    return Err("Selected organization is outside the analysis scope".into());
                }
                let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .map_err(|_| "Invalid analysis end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Analysis range must not exceed ten years".into());
                }
                with_selected_work_names(
                    routed_storage,
                    revision,
                    &report_type,
                    &organizations,
                    selected_name,
                    selected_names,
                    |analysis, scope| {
                        analysis.analysis_range_page(
                            revision,
                            scope,
                            &RangeQuery { from, to },
                            organization.as_deref(),
                            after.as_deref(),
                            limit,
                        )
                    },
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

command_args!(ExportRangeCsvArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    from: String => "from",
    to: String => "to",
    organizations: Vec<String> => "organizations",
    organization: Option<String> => "organization",
    destination: String => "destination",
    selected_name: Option<String> => "selectedName",
    selected_names: Option<native_name_selection::Selection> => "selectedNames",
});

#[tauri::command]
pub async fn native_export_range_csv(
    app: tauri::AppHandle,
    args: ExportRangeCsvArgs,
    workspace_token: Option<String>,
) -> Result<(), String> {
    let ExportRangeCsvArgs {
        revision,
        report_type,
        from,
        to,
        organizations,
        organization,
        destination,
        selected_name,
        selected_names,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                if !matches!(report_type.as_str(), "day" | "week" | "month") {
                    return Err("Unknown analysis report type".into());
                }
                if organizations.is_empty() || organizations.len() > 100 {
                    return Err("Select 1..=100 organizations for export".into());
                }
                if organization
                    .as_deref()
                    .is_some_and(|org| !organizations.iter().any(|x| x == org))
                {
                    return Err("Selected organization is outside the export scope".into());
                }
                let first = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                    .map_err(|_| "Invalid export start date".to_string())?;
                let last = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                    .map_err(|_| "Invalid export end date".to_string())?;
                if last < first || (last - first).num_days() > 3660 {
                    return Err("Export range must not exceed ten years".into());
                }
                // The file path is supplied by the explicit user-controlled Save dialog.
                // The D2 writer refuses existing files and uses a temporary file plus
                // an atomic hard link, so neither overwrite nor half-written CSV is possible.
                if destination.len() > 32767 {
                    return Err("Export destination is too long".into());
                }
                let path = std::path::Path::new(&destination);
                if !path.is_absolute()
                    || !path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
                {
                    return Err("Choose an absolute path ending in .csv".into());
                }
                with_selected_work_names(
                    routed_storage,
                    revision,
                    &report_type,
                    &organizations,
                    selected_name,
                    selected_names,
                    |analysis, scope| {
                        analysis.analysis_export_range(
                            revision,
                            scope,
                            &RangeQuery { from, to },
                            organization.as_deref(),
                            path,
                        )
                    },
                )
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}
