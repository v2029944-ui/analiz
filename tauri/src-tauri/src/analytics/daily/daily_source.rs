//! Revision-bound inputs for analysis of daily reports in an activated F-32 workspace.
use super::snapshot_cache::{fill_cached_range, SnapshotSize, RANGE_KEYS};
use super::*;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailySummaryRequest {
    pub revision: i64,
    pub data: DailyDataScope,
    pub organizations: Vec<String>,
    pub base: RangeQuery,
    pub current: RangeQuery,
}

#[derive(Debug, Serialize)]
pub struct DailySummary {
    pub revision: i64,
    pub data: DailyDataScope,
    pub base: RangeSummary,
    pub current: RangeSummary,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyTrendRequest {
    pub revision: i64,
    pub data: DailyDataScope,
    pub organizations: Vec<String>,
    pub range: RangeQuery,
    pub grouping: String,
    pub target: DailyTrendTarget,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DailyTrendTarget {
    Total {},
    Organizations {},
    Works {
        keys: Vec<String>,
        organization: Option<String>,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DailyTrendResult {
    Total { timeline: TimelineSummary },
    Organizations { timelines: OrganizationTrends },
    Works { timelines: Vec<WorkTrendSummary> },
}

impl DailySummaryRequest {
    fn comparison(&self) -> ComparisonQuery {
        ComparisonQuery {
            before: self.base.clone(),
            after: self.current.clone(),
            percent: 0.,
            min_count: 0.,
            min_amount: 0.,
        }
    }
}

pub struct DailyRead<'a> {
    pub revision: i64,
    pub data: &'a DailyDataScope,
    pub organizations: &'a [String],
    pub ranges: &'a [&'a RangeQuery],
}

impl Storage {
    pub fn with_daily_analysis_scope<T>(
        &self,
        input: DailyRead<'_>,
        selection: (&[String], &[String]),
        control: Option<&AnalysisReadControl>,
        read: impl FnOnce(&Analytics<'_>, &AnalysisScope) -> Result<T, AnalysisReadError>,
    ) -> Result<T, AnalysisReadError> {
        let DailyRead {
            revision,
            data,
            organizations,
            ranges,
        } = input;
        if let Some(control) = control {
            control.check()?;
        }
        if !self.parts_checkout && !self.personal_parts_read_only {
            return Err(
                "Аналитика по источникам доступна после активации формата общей базы.".into(),
            );
        }
        if !(1..=100).contains(&organizations.len()) {
            return Err("Select 1..=100 organizations for analysis".into());
        }
        for range in ranges {
            let (first, last) = range_bounds("day", range)?;
            if (last - first).num_days() > 3660 {
                return Err("Analysis range must not exceed ten years".into());
            }
        }
        if data
            .source_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 128)
        {
            return Err("Недопустимый идентификатор источника отчётов.".into());
        }

        self.with_analysis_work_selection(
            revision,
            "day",
            organizations,
            selection.0,
            selection.1,
            |analysis, scope| {
                let analysis = Analytics {
                    daily_data: Some(data),
                    ..analysis.with_read_control(control)
                };
                let result = read(&analysis, scope);
                // An export can already have published its file. Cancellation
                // before publication is checked by the writer itself.
                if result.is_err() {
                    analysis.check_read_control()?;
                }
                result
            },
        )
    }

    pub fn analysis_daily_summary(
        &self,
        request: &DailySummaryRequest,
        names: &[String],
        excluded_groups: &[String],
        control: Option<&AnalysisReadControl>,
    ) -> Result<DailySummary, AnalysisReadError> {
        self.with_daily_analysis_scope(
            DailyRead {
                revision: request.revision,
                data: &request.data,
                organizations: &request.organizations,
                ranges: &[&request.base, &request.current],
            },
            (names, excluded_groups),
            control,
            |analysis, scope| {
                analysis.with_cached_snapshot(
                    request.revision,
                    scope,
                    json!(["daily_summary", request.base, request.current]),
                    SnapshotSize::filled_ranges(RANGE_KEYS),
                    |tx| {
                        fill_cached_range(tx, scope, &request.base, 1)?;
                        fill_cached_range(tx, scope, &request.current, 2)
                    },
                    |tx| {
                        Ok(DailySummary {
                            revision: request.revision,
                            data: request.data.clone(),
                            base: range_summary(tx, scope, 1)?,
                            current: range_summary(tx, scope, 2)?,
                        })
                    },
                )
            },
        )
    }

    pub fn analysis_daily_structure(
        &self,
        request: &DailySummaryRequest,
        selection: (&[String], &[String]),
        metric: &str,
        limit: usize,
        control: Option<&AnalysisReadControl>,
    ) -> Result<Value, AnalysisReadError> {
        let current = ChangeQuery {
            method: "range".into(),
            from: request.current.from.clone(),
            to: request.current.to.clone(),
            percent: 0.,
            min_count: 0.,
            min_amount: 0.,
        };
        self.with_daily_analysis_scope(
            DailyRead {
                revision: request.revision,
                data: &request.data,
                organizations: &request.organizations,
                ranges: &[&request.base, &request.current],
            },
            selection,
            control,
            |analysis, scope| {
                Ok(analysis.advanced_composition_limit(
                    CompositionQuery {
                        revision: request.revision,
                        scope,
                        selection: &current,
                        grouping: Some("day"),
                        before: &request.base,
                        mode: "structure",
                        metric,
                    },
                    None,
                    limit,
                )?)
            },
        )
    }

    pub fn analysis_daily_comparison(
        &self,
        request: &DailySummaryRequest,
        selection: (&[String], &[String]),
        include_work_leaders: bool,
        control: Option<&AnalysisReadControl>,
    ) -> Result<ComparisonDashboard, AnalysisReadError> {
        self.with_daily_analysis_scope(
            DailyRead {
                revision: request.revision,
                data: &request.data,
                organizations: &request.organizations,
                ranges: &[&request.base, &request.current],
            },
            selection,
            control,
            |analysis, scope| {
                analysis.analysis_comparison_dashboard(
                    request.revision,
                    scope,
                    &request.comparison(),
                    include_work_leaders,
                )
            },
        )
    }

    pub fn analysis_daily_comparison_window(
        &self,
        request: &DailySummaryRequest,
        selection: (&[String], &[String]),
        organization: Option<&str>,
        page_index: usize,
        limit: usize,
        control: Option<&AnalysisReadControl>,
    ) -> Result<SqlPage<ComparisonValue>, AnalysisReadError> {
        if !(1..=50).contains(&limit) {
            return Err("Comparison page must contain 1..=50 rows".into());
        }
        self.with_daily_analysis_scope(
            DailyRead {
                revision: request.revision,
                data: &request.data,
                organizations: &request.organizations,
                ranges: &[&request.base, &request.current],
            },
            selection,
            control,
            |analysis, scope| {
                analysis.analysis_comparison_window(
                    request.revision,
                    scope,
                    &request.comparison(),
                    organization,
                    page_index,
                    limit,
                )
            },
        )
    }

    pub fn analysis_daily_trends(
        &self,
        request: &DailyTrendRequest,
        selection: (&[String], &[String]),
        control: Option<&AnalysisReadControl>,
    ) -> Result<DailyTrendResult, AnalysisReadError> {
        if !matches!(request.grouping.as_str(), "day" | "week" | "month" | "year") {
            return Err("Invalid daily analysis grouping".into());
        }
        self.with_daily_analysis_scope(
            DailyRead {
                revision: request.revision,
                data: &request.data,
                organizations: &request.organizations,
                ranges: &[&request.range],
            },
            selection,
            control,
            |analysis, scope| {
                let revision = request.revision;
                let range = &request.range;
                let grouping = Some(request.grouping.as_str());
                Ok(match &request.target {
                    DailyTrendTarget::Total {} => DailyTrendResult::Total {
                        timeline: analysis
                            .analysis_timeline_grouped(revision, scope, range, grouping)?,
                    },
                    DailyTrendTarget::Organizations {} => DailyTrendResult::Organizations {
                        timelines: analysis.analysis_organization_trends_grouped(
                            revision, scope, range, grouping,
                        )?,
                    },
                    DailyTrendTarget::Works { keys, organization } => DailyTrendResult::Works {
                        timelines: analysis.analysis_work_timelines_grouped(
                            revision,
                            scope,
                            range,
                            organization.as_deref(),
                            keys,
                            grouping,
                        )?,
                    },
                })
            },
        )
    }
}
