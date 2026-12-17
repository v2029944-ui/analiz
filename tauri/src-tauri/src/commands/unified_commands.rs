//! Bounded IPC adapters for the canonical interface. Domain methods retain
//! revision checks, streaming, transaction and source-integrity ownership.
use crate::native_analysis_queries::{cancellable_operation, cancellable_read};
use crate::storage::shared_runtime::ReviewedWorkspace;
use crate::{native_advanced_analysis::AdvancedRequest, storage::*};
use std::path::Path;
use tauri::{ipc::JavaScriptChannelId, AppHandle, Manager, Webview};

command_args!(PeriodOptionsArgs {
    revision: i64 => "revision",
    report_type: String => "reportType",
    grouping: Option<String> => "grouping",
    after: Option<String> => "after",
    limit: usize => "limit",
    week_calendar_month: Option<String> => "weekCalendarMonth",
});

#[tauri::command]
pub async fn unified_period_options(
    app: AppHandle,
    args: PeriodOptionsArgs,
    workspace_token: Option<String>,
) -> Result<UnifiedPeriodOptions, String> {
    let PeriodOptionsArgs {
        revision,
        report_type,
        grouping,
        after,
        limit,
        week_calendar_month,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                routed_storage.unified_period_options(
                    revision,
                    &report_type,
                    grouping.as_deref(),
                    after.as_deref(),
                    limit,
                    week_calendar_month.as_deref(),
                )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

command_args!(NameOptionsArgs {
    revision: i64 => "revision",
    search: String => "search",
    after: Option<String> => "after",
    limit: usize => "limit",
    page_index: Option<usize> => "pageIndex",
    selected_keys: Option<Vec<String>> => "selectedKeys",
    all_series: Option<bool> => "allSeries",
    parent_key: Option<String> => "parentKey",
    work_picker: Option<bool> => "workPicker",
    excluded_group_keys: Option<Vec<String>> => "excludedGroupKeys",
});

#[tauri::command]
pub async fn unified_name_options(
    app: AppHandle,
    args: NameOptionsArgs,
    workspace_token: Option<String>,
) -> Result<UnifiedNameOptions, String> {
    let NameOptionsArgs {
        revision,
        search,
        after,
        limit,
        page_index,
        selected_keys,
        all_series,
        parent_key,
        work_picker,
        excluded_group_keys,
    } = args;
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                let store = routed_storage;
                if let Some(keys) = excluded_group_keys {
                    if work_picker == Some(true)
                        || !search.is_empty()
                        || after.is_some()
                        || selected_keys.is_some()
                        || all_series.unwrap_or(false) == parent_key.is_some()
                    {
                        return Err(
                            "Group exclusions require a work series or group details".into()
                        );
                    }
                    let index = page_index.ok_or("Group exclusions require a page index")?;
                    let keys = crate::native_name_selection::normalize_group_keys(keys)?;
                    return store.unified_work_series_excluding_groups(
                        revision,
                        parent_key.as_deref(),
                        index,
                        limit,
                        &keys,
                    );
                }
                if work_picker == Some(true) {
                    let index = page_index.ok_or("Work picker requires a page index")?;
                    if after.is_some()
                        || selected_keys.is_some()
                        || all_series == Some(true)
                        || (parent_key.is_some() && !search.is_empty())
                    {
                        return Err("Invalid work picker query".into());
                    }
                    return store.unified_work_picker_at_page(
                        revision,
                        &search,
                        parent_key.as_deref(),
                        index,
                        limit,
                    );
                }
                if let Some(parent) = &parent_key {
                    let index = page_index.ok_or("Group details require a page index")?;
                    if !search.is_empty()
                        || after.is_some()
                        || selected_keys.is_some()
                        || all_series == Some(true)
                    {
                        return Err("Group details cannot be combined with a name filter".into());
                    }
                    return store.unified_group_children_at_page(revision, parent, index, limit);
                }
                if all_series == Some(true) {
                    let index = page_index.ok_or("Work series requires a page index")?;
                    if !search.is_empty() || after.is_some() || selected_keys.is_some() {
                        return Err("Work series cannot be combined with a name filter".into());
                    }
                    return store.unified_work_series_at_page(revision, index, limit);
                }
                if let Some(keys) = &selected_keys {
                    if !search.is_empty() || page_index.is_some() || after.is_some() || limit != 50
                    {
                        return Err(
                            "Selected name lookup cannot be combined with search or paging".into(),
                        );
                    }
                    return store.unified_selected_name_options(revision, keys);
                }
                if let Some(index) = page_index {
                    if after.is_some() {
                        return Err("Do not combine a cursor and a page index".into());
                    }
                    store.unified_name_options_at_page(revision, &search, index, limit)
                } else {
                    store.unified_name_options(revision, &search, after.as_deref(), limit)
                }
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

command_args!(ChangesPageArgs {
    request: AdvancedRequest => "request",
    daily_data: Option<DailyDataScope> => "dailyData",
    options: UnifiedChangeOptions => "options",
    after: Option<String> => "after",
    page_index: Option<usize> => "pageIndex",
});

#[tauri::command]
pub async fn unified_changes_page(
    app: AppHandle,
    webview: Webview,
    args: ChangesPageArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<UnifiedChangesPage, AnalysisReadError> {
    let ChangesPageArgs {
        request,
        daily_data,
        options,
        after,
        page_index,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |routed_storage, control| {
            if page_index.is_some() && after.is_some() {
                return Err("Do not combine a cursor and a page index".into());
            }
            let store = routed_storage;
            request.with_selected_scope(
                store,
                daily_data.as_ref(),
                None,
                control,
                |analysis, revision, scope, query, grouping| {
                    if let Some(index) = page_index {
                        return analysis.unified_changes_page_at_page(
                            revision, scope, query, grouping, &options, index,
                        );
                    }
                    analysis.unified_changes_page(
                        revision,
                        scope,
                        query,
                        grouping,
                        &options,
                        after.as_deref(),
                    )
                },
            )
        },
    )
    .await
}

command_args!(ChangesCsvArgs {
    request: AdvancedRequest => "request",
    daily_data: Option<DailyDataScope> => "dailyData",
    options: UnifiedChangeOptions => "options",
    destination: String => "destination",
});

#[tauri::command]
pub async fn unified_changes_csv(
    app: AppHandle,
    webview: Webview,
    args: ChangesCsvArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<(), String> {
    let ChangesCsvArgs {
        request,
        daily_data,
        options,
        destination,
    } = args;
    let path = Path::new(&destination);
    if destination.len() > 32767
        || !path.is_absolute()
        || !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
    {
        return Err("Choose an absolute CSV file path".into());
    }
    let legacy = daily_data.is_none();
    let export = move |store: &Storage, control: Option<&AnalysisReadControl>| {
        request.with_selected_scope(
            store,
            daily_data.as_ref(),
            None,
            control,
            |analysis, revision, scope, query, grouping| {
                analysis.unified_changes_csv(
                    revision,
                    scope,
                    query,
                    grouping,
                    &options,
                    Path::new(&destination),
                )
            },
        )
    };
    if legacy {
        return tauri::async_runtime::spawn_blocking(move || {
            crate::native_shared_runtime::execute(
                &app,
                workspace_token.as_deref(),
                crate::storage::shared_runtime::Access::Read,
                |store| export(store, None).map_err(Into::into),
            )
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    cancellable_operation(app, webview, control, workspace_token, false, export)
        .await
        .map_err(Into::into)
}

command_args!(PatternPageArgs {
    request: AdvancedRequest => "request",
    mode: String => "mode",
    window_size: i32 => "windowSize",
    options: UnifiedPatternOptions => "options",
    after: Option<String> => "after",
    page_index: Option<usize> => "pageIndex",
    daily_data: Option<DailyDataScope> => "dailyData",
});

#[tauri::command]
pub async fn unified_pattern_page(
    app: AppHandle,
    webview: Webview,
    args: PatternPageArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<PatternPage, AnalysisReadError> {
    let PatternPageArgs {
        request,
        mode,
        window_size,
        options,
        after,
        page_index,
        daily_data,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            if page_index.is_some() && after.is_some() {
                return Err("Do not combine a cursor and a page index".into());
            }
            request.with_selected_scope(
                store,
                daily_data.as_ref(),
                None,
                control,
                |analysis, revision, scope, query, grouping| {
                    if let Some(index) = page_index {
                        return analysis
                            .unified_pattern_page_at_page(
                                PatternQuery {
                                    revision,
                                    scope,
                                    selection: query,
                                    grouping,
                                    mode: &mode,
                                    window: window_size,
                                },
                                &options,
                                index,
                            )
                            .map_err(AnalysisReadError::from);
                    }
                    analysis
                        .unified_pattern_page(
                            PatternQuery {
                                revision,
                                scope,
                                selection: query,
                                grouping,
                                mode: &mode,
                                window: window_size,
                            },
                            &options,
                            after.as_deref(),
                        )
                        .map_err(AnalysisReadError::from)
                },
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn unified_comparison_page(
    app: AppHandle,
    request: AdvancedRequest,
    before: RangeQuery,
    organization: Option<String>,
    after: Option<String>,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<Vec<ComparisonValue>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if !(1..=50).contains(&limit) {
                    return Err("Comparison page must contain 1..=50 rows".into());
                }
                let store = routed_storage;
                let organization = organization.as_deref();
                request.with_comparison_scope(
                    store,
                    before,
                    organization,
                    |analysis, revision, scope, query| {
                        analysis.analysis_comparison_page(
                            revision,
                            scope,
                            query,
                            organization,
                            after.as_deref(),
                            limit,
                        )
                    },
                )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_comparison_window(
    app: AppHandle,
    request: AdvancedRequest,
    before: RangeQuery,
    organization: Option<String>,
    page_index: usize,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<SqlPage<ComparisonValue>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                if !(1..=50).contains(&limit) {
                    return Err("Comparison page must contain 1..=50 rows".into());
                }
                let store = routed_storage;
                let organization = organization.as_deref();
                request.with_comparison_scope(
                    store,
                    before,
                    organization,
                    |analysis, revision, scope, query| {
                        analysis
                            .analysis_comparison_window(
                                revision,
                                scope,
                                query,
                                organization,
                                page_index,
                                limit,
                            )
                            .map_err(Into::into)
                    },
                )
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

command_args!(OrganizationWorkWindowArgs {
    request: AdvancedRequest => "request",
    page_index: usize => "pageIndex",
    limit: usize => "limit",
    selected_keys: Option<Vec<String>> => "selectedKeys",
    daily_data: Option<DailyDataScope> => "dailyData",
    base_org: Option<String> => "baseOrg",
});

#[tauri::command]
pub async fn unified_organization_work_window(
    app: AppHandle,
    webview: Webview,
    args: OrganizationWorkWindowArgs,
    workspace_token: Option<String>,
    control: Option<JavaScriptChannelId>,
) -> Result<OrganizationWorkWindow, AnalysisReadError> {
    let OrganizationWorkWindowArgs {
        request,
        page_index,
        limit,
        selected_keys,
        daily_data,
        base_org,
    } = args;
    cancellable_read(
        app,
        webview,
        control,
        workspace_token,
        move |store, control| {
            request.with_selected_scope(
                store,
                daily_data.as_ref(),
                None,
                control,
                |analysis, revision, scope, query, _| {
                    let range = RangeQuery {
                        from: query.from.clone(),
                        to: query.to.clone(),
                    };
                    let mut page = analysis.organization_work_window(
                        revision,
                        scope,
                        &range,
                        page_index,
                        limit,
                        selected_keys.as_deref(),
                    )?;
                    if let Some(org) = &base_org {
                        page.compare_to(org)?;
                    }
                    Ok(page)
                },
            )
        },
    )
    .await
}

#[tauri::command]
pub async fn unified_group_audit_page(
    app: AppHandle,
    request: AdvancedRequest,
    mode: String,
    search: String,
    offset: i64,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<UnifiedGroupAuditPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| {
                let store = routed_storage;
                request.with_range_scope(store, |analysis, revision, scope, range, _| {
                    analysis.unified_group_audit_page(
                        revision,
                        scope,
                        range,
                        GroupAuditFilter {
                            mode: &mode,
                            search: &search,
                        },
                        offset,
                        limit,
                    )
                })
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

command_args!(GroupAuditAssignArgs {
    request: AdvancedRequest => "request",
    mode: String => "mode",
    search: String => "search",
    excluded: Vec<String> => "excluded",
    expected_count: usize => "expectedCount",
    group: String => "group",
});

#[tauri::command]
pub async fn unified_group_audit_assign(
    app: AppHandle,
    args: GroupAuditAssignArgs,
    workspace_token: Option<String>,
) -> Result<ManagementReceipt, String> {
    let GroupAuditAssignArgs {
        request,
        mode,
        search,
        excluded,
        expected_count,
        group,
    } = args;
    let group = crate::unified_management::group_handle(Some(group))?.ok_or("Выберите группу.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let workspace = workspace_token.as_deref();
        // Resolve the bounded selection at its captured revision. The staged
        // save checks the same revision and workspace again before committing.
        let (revision, works) =
            crate::native_shared_runtime::execute_cached_read(&app, workspace, |store| {
                request.with_range_scope(store, |analysis, revision, scope, range, _| {
                    let works = analysis.unified_group_audit_assignment(
                        revision,
                        scope,
                        range,
                        GroupAuditFilter {
                            mode: &mode,
                            search: &search,
                        },
                        &excluded,
                        expected_count,
                    )?;
                    Ok((revision, works))
                })
            })
            .map_err(|error| error.to_string())?;
        crate::native_management::save_staged_settings(
            &app,
            workspace,
            revision,
            shared_runtime::ReportIndependentEdit::AssignWorks {
                works,
                group: Some(group),
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_rename_organizations(
    app: AppHandle,
    revision: i64,
    names: Vec<String>,
    destination: String,
    workspace_token: Option<String>,
) -> Result<ManagementReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<shared_runtime::Runtime>().rename_organizations(
            &app.state::<AppRestoreLock>(),
            workspace_token.as_deref(),
            revision,
            &names,
            Path::new(&destination),
            &ManagementJob::new(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_clear_reports(
    app: AppHandle,
    revision: i64,
    workspace_token: Option<String>,
    expected_generation: Option<u64>,
) -> Result<ManagementReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<shared_runtime::Runtime>()
            .clear_workspace_reports_reviewed(
                &app.state::<AppRestoreLock>(),
                workspace_token.as_deref(),
                revision,
                expected_generation,
                &ManagementJob::new(),
            )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_report_deletion_count(
    app: AppHandle,
    revision: i64,
    scope: crate::storage::UnifiedReportDeletion,
    workspace_token: Option<String>,
) -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |store| store.unified_report_deletion_count(revision, &scope),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_delete_reports(
    app: AppHandle,
    revision: i64,
    scope: crate::storage::UnifiedReportDeletion,
    confirmed_count: i64,
    workspace_token: Option<String>,
    expected_generation: Option<u64>,
) -> Result<ManagementReceipt, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<shared_runtime::Runtime>()
            .delete_workspace_reports_reviewed(
                &app.state::<AppRestoreLock>(),
                ReviewedWorkspace {
                    workspace: workspace_token.as_deref(),
                    revision,
                    generation: expected_generation,
                },
                &scope,
                confirmed_count,
                &ManagementJob::new(),
            )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_report_page(
    app: AppHandle,
    revision: i64,
    filter: ManagementReportFilter,
    after: Option<ManagementReportCursor>,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<Vec<ManagementReport>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                if !(1..=50).contains(&limit) {
                    return Err("Report page must contain 1..=50 rows".into());
                }
                routed_storage.management_report_page(revision, &filter, after.as_ref(), limit)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_report_summary(
    app: AppHandle,
    revision: i64,
    filter: ManagementReportFilter,
    workspace_token: Option<String>,
) -> Result<ManagementReportSummary, AnalysisReadError> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute_cached_read(
            &app,
            workspace_token.as_deref(),
            |routed_storage| routed_storage.management_report_summary(revision, &filter),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_report_org_page(
    app: AppHandle,
    revision: i64,
    id: String,
    after: Option<i64>,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<Vec<(i64, String)>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                if !(1..=50).contains(&limit) {
                    return Err("Report organization page must contain 1..=50 rows".into());
                }
                routed_storage.management_report_org_page(revision, &id, after, limit)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_quality_page(
    app: AppHandle,
    revision: i64,
    filter: UnifiedQualityFilter,
    offset: u32,
    limit: usize,
    workspace_token: Option<String>,
) -> Result<UnifiedQualityPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| routed_storage.unified_quality_page(revision, &filter, offset, limit),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_calendar(
    app: AppHandle,
    revision: i64,
    year: i32,
    workspace_token: Option<String>,
) -> Result<UnifiedCalendar, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::CachedRead,
            |routed_storage| routed_storage.unified_calendar(revision, year),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_quality_csv(
    app: AppHandle,
    revision: i64,
    filter: UnifiedQualityFilter,
    destination: String,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                routed_storage.unified_quality_csv(revision, &filter, Path::new(&destination))
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn unified_group_audit_csv(
    app: AppHandle,
    request: AdvancedRequest,
    mode: String,
    search: String,
    destination: String,
    workspace_token: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::native_shared_runtime::execute(
            &app,
            workspace_token.as_deref(),
            crate::storage::shared_runtime::Access::Read,
            |routed_storage| {
                let store = routed_storage;
                request.with_range_scope(store, |analysis, revision, scope, range, _| {
                    analysis.unified_group_audit_csv(
                        revision,
                        scope,
                        range,
                        &mode,
                        &search,
                        Path::new(&destination),
                    )
                })
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
