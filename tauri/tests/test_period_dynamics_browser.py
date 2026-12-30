"""Exercise the prepared desktop renderer against bounded synthetic IPC responses."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from mimetypes import guess_type
from pathlib import Path
from urllib.parse import urlsplit
from xml.etree import ElementTree

from playwright.sync_api import expect, sync_playwright
from reference_data_smoke import (
    apply_filter_edits,
    choose_calendar_date,
    select_filter_period,
)
from reference_organization_contrast import check_organization_contrast
from reference_shell_layout import (
    check_sidebar_date_labels,
    check_sidebar_shift_labels,
    check_widescreen_margins,
)
from shared_period_controls import common_filters, common_period, select_standard_report

ROOT = Path(__file__).resolve().parents[2]


class PreparedDesktop(unittest.TestCase):
    historical = False

    @classmethod
    def setUpClass(cls, **launch_options):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        # Windows can return an 8.3 alias for TEMP. Compare canonical paths in serve().
        cls.output = Path(temp.name).resolve()
        subprocess.run(
            [
                "node",
                "-e",
                'require("./tauri/prepare.cjs").prepare({output:process.argv[1]})',
                str(cls.output),
            ],
            cwd=ROOT,
            check=True,
        )
        playwright = sync_playwright().start()
        cls.addClassCleanup(playwright.stop)
        cls.browser = playwright.chromium.launch(
            executable_path=os.environ.get("ANALIZ_QA_BROWSER")
            or shutil.which("chromium"),
            **launch_options,
        )
        cls.addClassCleanup(cls.browser.close)

    def serve(self, route):
        name = urlsplit(route.request.url).path.lstrip("/") or "index.html"
        path = (self.output / name).resolve()
        if self.output not in path.parents or not path.is_file():
            route.abort()
        else:
            route.fulfill(
                path=path,
                content_type=guess_type(path)[0] or "application/octet-stream",
            )

    def setUp(self):
        context = self.browser.new_context(
            viewport={"width": 1440, "height": 1050}, accept_downloads=True
        )
        self.addCleanup(context.close)
        self.page = context.new_page()
        self.page.route("https://desktop.local.test/**", self.serve)
        self.page.add_init_script(
            path=str(ROOT / "tests/fixtures/calendar-transport.js")
        )
        self.page.add_init_script(path=str(ROOT / "tests/fixtures/report-calendar.js"))
        self.page.add_init_script(
            path=str(ROOT / "tests/fixtures/period-dynamics-desktop.js")
        )
        self.page.goto("https://desktop.local.test/")
        select_standard_report(self.page, historical=self.historical)
        common_period(self.page, "День", "2024-02-01", "2024-02-04", base="2024-01-01")
        self.page.evaluate("""async () => {
            const scope=fixture.scope();
            await referenceFilters.setOrganizations(scope.organizations);
            await referenceFilters.setWorks(false,new Map(scope.nameRows.map(row=>[row.key,row])));
            referenceDesktop.openPanel('comparison');
        }""")
        self.panel = self.page.locator("#comparison")
        self.dynamic = self.panel.locator(".period-dynamics")
        self.view = self.panel.get_by_role(
            "button", name="Динамика периодов", exact=True
        )
        self.totals = self.panel.get_by_role("button", name="Итоги", exact=True)

    def screenshot(self, name):
        destination = os.environ.get("PERIOD_DYNAMICS_SCREENSHOTS")
        if destination:
            target = Path(destination)
            target.mkdir(parents=True, exist_ok=True)
            self.page.evaluate("window.scrollTo(0,0)")
            self.page.screenshot(
                path=str(target / name),
                animations="disabled",
                full_page=True,
                clip=self.panel.bounding_box(),
            )


class WideChartTable(PreparedDesktop):
    @classmethod
    def setUpClass(cls):
        super().setUpClass(
            ignore_default_args=["--hide-scrollbars"],
            args=["--disable-features=OverlayScrollbar"],
        )

    def test_scroll_wide_detail_table(self):
        from reference_table_scroll import check_tables

        check_tables(self)


class PeriodDynamics(PreparedDesktop):
    def test_history_mode_stays_put_while_the_delayed_activity_bar_opens_and_closes(self):
        page = self.page
        page.set_viewport_size({"width": 1440, "height": 710})
        page.evaluate("""() => {
            const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke=async (cmd,args)=>{
                if(cmd!=='unified_changes_page')return invoke(cmd,args);
                if(window.holdHistory)await new Promise(done=>window.releaseHistory=done);
                return {rows:[],total_rows:0,missing_examples:[],
                    summary:{grown:0,fallen:0,new:0,gone:0,rows:0,totals:{rows:0,missing_pairs:0}}};
            };
            referenceDesktop.openPanel('changes');
        }""")
        expect(page.locator("#changes")).to_have_attribute("data-empty", "filtered")
        options = page.locator("#changesMoreOptions")
        if not options.evaluate("e=>e.open"):
            options.locator(":scope > summary").click()
        mode = page.locator("#changesMode")
        activity = page.locator("#appActivity")
        for offset in (None, 0, 60):
            with self.subTest(offset=offset):
                expect(activity).to_be_hidden()
                if offset == 0:
                    page.evaluate("showDesktopNotice('Проверка сохранена','info')")
                    expect(page.locator("#flash")).to_be_visible()
                start = mode.evaluate("""async (field,offset)=>{
                    field.focus({preventScroll:true});
                    window.scrollTo(0,offset===null?0:document.scrollingElement.scrollHeight-innerHeight-offset);
                    await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
                    window.holdHistory=true;
                    return field.getBoundingClientRect().top;
                }""", offset)
                target = "all" if mode.input_value() != "all" else "strong"
                mode.select_option(target)
                expect(activity).to_be_visible()
                expect(mode).to_be_focused()
                during = mode.bounding_box()["y"]
                page.evaluate("window.holdHistory=false;window.releaseHistory()")
                expect(activity).to_be_hidden()
                expect(mode).to_be_focused()
                self.assertAlmostEqual(during, start, delta=1)
                self.assertAlmostEqual(mode.bounding_box()["y"], start, delta=0.5)

    def test_missing_week_waits_for_calendar_response(self):
        page = self.page
        page.evaluate("""() => {
            const resolve = calendarFixture.nativeFilterPeriods;
            calendarFixture.nativeFilterPeriods = async request => {
                if (request.kind === 'week' && request.current.from === '2025-01-06') {
                    window.delayedWeek = true;
                    await new Promise(done => setTimeout(done, 350));
                }
                return resolve(request);
            };
        }""")
        common_period(page, "Неделя", "2025-01-06")
        self.assertTrue(page.evaluate("window.delayedWeek"))
        page.wait_for_function(
            """() => referenceFilters.scope?.from === '2025-01-06' &&
                referenceFilters.scope?.to === '2025-01-12'""",
            timeout=5000,
        )
        # An identical selection is a valid no-op with Apply disabled.
        common_period(page, "Неделя", "2025-01-06")
        self.assertEqual(page.evaluate("referenceFilters.scope.from"), "2025-01-06")

    def test_organization_picker_text_contrast(self):
        check_organization_contrast(self.page, common_filters(self.page), self.output)

    def test_calendar_swaps_a_whole_year_without_blank_cards_or_a_second_read(self):
        page = self.page
        page.evaluate("""() => {
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            window.yearReads = [];
            __TAURI__.core.invoke = async (command, args) => {
                if (command !== 'native_report_year') return invoke(command, args);
                const {year} = args.request;
                yearReads.push(year);
                if (year === yearReads[0] - 1)
                    await new Promise(resolve => window.finishPrevious = resolve);
                if (year !== yearReads[0]) return reportCalendar(year);
                const point = {available_reports:1, available_total:{count:1,amount:421}};
                return reportCalendar(year, {annual:point,months:{
                    '01':{status:'complete',loaded:1,reports:1,sources:['day'],point}
                }});
            };
        }""")
        page.locator("#refImport").click()
        page.locator("#unifiedUploadCalendar").click()
        grid = page.locator("#reportCalendar")
        heading = page.locator("#referenceReportYear")
        status = page.locator(".calendar-year-status")
        activity = page.locator("#appActivity")
        back, forward = page.locator("#calendarPrev"), page.locator("#calendarNext")
        expect(status).to_contain_text("421,00")
        year = page.evaluate("yearReads[0]")
        page.wait_for_function("typeof window.finishPrevious === 'function'")
        expect(grid).to_have_attribute("aria-busy", "false")
        expect(heading).to_have_text(f"{year} год")
        before = grid.bounding_box()
        position = back.bounding_box()["y"]
        expect(activity).to_be_hidden()
        back.press("Enter")
        expect(activity).to_contain_text(f"Загружаем {year - 1} год")
        expect(activity).to_be_in_viewport(ratio=1)
        expect(status).to_contain_text("421,00")
        self.assertEqual(grid.bounding_box(), before)
        expect(heading).to_have_text(f"{year} год")
        expect(grid).to_have_attribute("aria-busy", "true")
        self.assertTrue(grid.evaluate("el => el.inert"))
        self.assertEqual(
            grid.locator("button").evaluate_all("nodes => nodes.map(n => n.dataset.month)"),
            [f"{year}-{m:02d}" for m in range(1, 13)],
        )
        expect(back).to_be_focused()
        self.assertAlmostEqual(back.bounding_box()["y"], position, delta=1)
        page.evaluate("finishPrevious()")
        expect(heading).to_have_text(f"{year - 1} год")
        expect(activity).to_be_hidden()
        expect(grid).to_have_attribute("aria-busy", "false")
        self.assertFalse(grid.evaluate("el => el.inert"))
        expect(grid.locator("button").first).to_have_attribute("data-month", f"{year - 1}-01")
        expect(status).not_to_contain_text("421,00")
        for axis in ("y", "height"):
            self.assertAlmostEqual(grid.bounding_box()[axis], before[axis], delta=1)
        # The initial year is still cached. Return in the same event turn.
        rendered = forward.evaluate("""el => {
            el.click();
            return Array.from(document.querySelectorAll('#reportCalendar button'), n => n.dataset.month);
        }""")
        self.assertEqual(rendered, [f"{year}-{m:02d}" for m in range(1, 13)])
        expect(status).to_contain_text("421,00")
        self.assertEqual(page.evaluate("yearReads.filter(y => y===yearReads[0])"), [year])
        self.assertEqual(page.evaluate("yearReads.filter(y => y===yearReads[0]-1)"), [year - 1])

    def test_report_and_group_tabs_keep_the_rendered_page_on_return(self):
        page = self.page
        page.evaluate("""() => {
            const invoke = window.__TAURI__.core.invoke.bind(window.__TAURI__.core);
            window.tabReads = {groups: 0, calendar: [], quality: 0};
            window.__TAURI__.core.invoke = async (command, args) => {
                if (command === 'unified_management_page') {
                    const groups = args.kind === 'groups' || args.kind === 'group_tree';
                    if (groups) ++tabReads.groups;
                    return groups ? {rows:[{id:'g',handle:'g',name:'Проверочная группа',members:0}],total:1}
                                  : {rows:[],total:0,grouped:0};
                }
                if (command === 'native_report_year') {
                    tabReads.calendar.push(args.request.year);
                    return reportCalendar(args.request.year);
                }
                if (command === 'unified_quality_page') {
                    ++tabReads.quality;
                    return {issues:[],counts:{},total:0};
                }
                return invoke(command, args);
            };
        }""")
        page.locator("#refSettings").click()
        group_tab = page.locator('.tool-tabs [data-section="groups"]')
        settings_tab = page.locator('.tool-tabs [data-section="storage"]')
        group_tab.click()
        group = page.locator("#groupList details").first
        expect(group).to_contain_text("Проверочная группа")
        group.evaluate("element => element.dataset.retained = 'yes'")
        settings_tab.click()
        group_tab.click()
        expect(group).to_have_attribute("data-retained", "yes")

        page.locator("#refImport").click()
        calendar_tab = page.locator("#unifiedUploadCalendar")
        quality_tab = page.locator("#unifiedUploadQuality")
        calendar_tab.click()
        month = page.locator("#reportCalendar button").first
        expect(month).to_contain_text(re.compile("январь", re.IGNORECASE))
        month.evaluate("element => element.dataset.retained = 'yes'")
        quality_tab.click()
        expect(page.locator("#qualitySummary")).to_contain_text(
            "Замечаний по выбранным условиям нет"
        )
        calendar_tab.click()
        expect(month).to_have_attribute("data-retained", "yes")
        quality_tab.click()
        expect(page.locator("#qualitySummary")).to_contain_text(
            "Замечаний по выбранным условиям нет"
        )
        reads = page.evaluate("tabReads")
        years = reads.pop("calendar")
        self.assertEqual(reads, {"groups": 1, "quality": 1})
        # Only adjacent, distinct preloads are allowed in addition to this year.
        self.assertEqual(len(years), len(set(years)))
        self.assertTrue(set(years).issubset({years[0] - 1, years[0], years[0] + 1}))

    def test_period_comparison_keeps_results_visible_while_reopening(self):
        self.view.click()
        result = self.dynamic.locator(".period-dynamics-totals")
        expect(result.locator("table").first).to_be_visible()
        self.page.locator('.tool-tabs [data-section="chartPanel"]').click()
        self.page.evaluate("fixture.delays.push('2024-02-01')")
        self.page.locator('.tool-tabs [data-section="comparison"]').click()
        self.page.wait_for_function(
            "fixture.holds.some(read => read.from === '2024-02-01')"
        )
        expect(result.locator("table").first).to_be_visible()
        self.page.evaluate("fixture.holds.forEach(read => read.resolve())")
        expect(self.dynamic).to_have_attribute("aria-busy", "false")

    def test_chart_breakdown_preserves_shared_controls_and_metrics(self):
        page = self.page
        page.locator('.tool-tabs [data-section="chartPanel"]').click()
        settings = page.locator("#chartPanel .detail-settings")
        metrics = settings.get_by_role("group", name="Показатели", exact=True)
        expect(settings.get_by_text("По фильтрам", exact=True)).to_have_count(0)
        expect(metrics.locator("input:checked")).to_have_value("amount")
        metrics.get_by_role("checkbox", name="Количество", exact=True).check()
        metrics.get_by_role("checkbox", name="Сумма / количество").check()
        metrics.get_by_role("checkbox", name="Сумма", exact=True).uncheck()
        positions = """bar => {
            const origin=bar.getBoundingClientRect();
            return [...bar.querySelectorAll('.chart-mode-controls,#chartPeriodGroupingLabel,#chartBreakdownLabel,'+
                '#chartMetricsWrap,#chartOrientationLabel,#chartPeriodSpacingLabel,#chartHeightLabel,#hideEmptyPeriods')]
                .filter(node=>node.offsetHeight).map(node=>{
                    const box=node.getBoundingClientRect();
                    return [node.id,Math.round(box.left-origin.left),Math.round(box.top-origin.top),Math.round(box.width)];
                });
        }"""
        for width, mode in [
            (1920, "line"),
            (1280, "bar"),
            (1024, "table"),
            (390, "line"),
        ]:
            with self.subTest(width=width, mode=mode):
                page.set_viewport_size({"width": width, "height": 900})
                settings.locator(
                    "[data-reference-line]"
                    if mode == "line"
                    else f'[data-chart="{mode}"]'
                ).click()
                expect(page.locator("#chartsContainer")).to_have_attribute(
                    "aria-busy", "false"
                )
                original = settings.evaluate(positions)
                for kind in ("organizations", "works"):
                    settings.locator(
                        f'#chartBreakdownLabel button[value="{kind}"]'
                    ).click()
                    expect(page.locator("#chartsContainer")).to_have_attribute(
                        "aria-busy", "false"
                    )
                    self.assertEqual(settings.evaluate(positions), original)
                    self.assertEqual(
                        metrics.locator("input:checked").evaluate_all(
                            "boxes=>boxes.map(b=>b.value)"
                        ),
                        ["count", "average"],
                    )
                    self.assertEqual(
                        settings.locator("#chartOrgScopeLabel").is_visible(),
                        kind == "organizations",
                    )
                    self.assertEqual(
                        settings.locator("#chartSeriesLayoutLabel").is_visible(),
                        kind == "organizations" and mode != "table",
                    )
                    if mode == "table":
                        expect(page.locator("#dataTable table")).to_have_count(
                            1 if kind == "organizations" else 2
                        )
                    else:
                        expect(
                            page.locator("#chartsContainer .metric-chart h3")
                        ).to_have_text(
                            [
                                re.compile(r"^Количество ·"),
                                re.compile(r"^Сумма / количество ·"),
                            ]
                        )
        self.assertEqual(page.evaluate("referenceFilters.scope.metric"), "amount")

    def test_comparison_first_read_does_not_flash_footer_or_progress(self):
        page = self.page
        page.locator('.tool-tabs [data-section="chartPanel"]').click()
        pending = page.evaluate("""() => {
            unifiedUI.publishScope(null);
            unifiedUI.publishScope(fixture.scope());
            const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke=async (command,args)=>{
                if(command==='unified_comparison_window')await new Promise(resolve=>window.finishRead=resolve);
                return invoke(command,args);
            };
            document.querySelector('.tool-tabs [data-section="comparison"]').click();
            return [comparisonTable.getAttribute('aria-busy'),comparisonUpdateStatus.textContent];
        }""")
        self.assertEqual(pending, ["true", ""])
        page.wait_for_function('typeof window.finishRead === "function"')
        help_section = self.panel.locator(":scope > .quick-help")
        expect(help_section).to_be_hidden()
        expect(self.panel.locator("#contributions")).to_be_hidden()
        expect(self.panel.locator(".detail-settings")).to_be_visible()
        page.evaluate("finishRead()")
        expect(self.panel.locator("#referenceComparisonTotals")).to_be_visible()
        expect(help_section).to_be_visible()
        expect(self.panel.locator("#contributions")).to_be_visible()

    def test_comparison_retains_results_during_period_department_and_tab_changes(self):
        page = self.page
        summary = page.locator("#referenceComparisonTotals")
        output = page.locator("#comparisonTable")
        status = page.locator("#comparisonUpdateStatus")
        expect(summary).to_be_visible()
        expect(output).to_have_attribute("aria-busy", "false")
        page.evaluate("""() => {
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            window.pendingComparison = {command:null, reads:[]};
            __TAURI__.core.invoke = async (command,args) => {
                if(command===pendingComparison.command)
                    await new Promise(resolve=>pendingComparison.reads.push(resolve));
                return invoke(command,args);
            };
        }""")

        def hold(command="unified_comparison_window"):
            page.evaluate("(command)=>{pendingComparison.command=command;}", command)

        def expect_retained():
            page.wait_for_function("pendingComparison.reads.length > 0")
            expect(summary).to_be_visible()
            expect(output.locator("table").first).to_be_visible()
            expect(output).to_have_attribute("aria-busy", "true")
            expect(status).to_have_text("Обновление сравнения…")
            self.assertTrue(output.evaluate("node=>node.inert"))

        def resolve():
            page.evaluate(
                "pendingComparison.command=null;pendingComparison.reads.splice(0).forEach(resolve=>resolve())"
            )
            expect(output).to_have_attribute("aria-busy", "false")
            expect(status).to_be_empty()

        page.locator('.tool-tabs [data-section="chartPanel"]').click()
        hold()
        page.locator('.tool-tabs [data-section="comparison"]').click()
        expect_retained()
        pager = page.locator("#comparisonTable + .sql-pager")
        expect(pager).to_be_visible()
        self.assertTrue(pager.evaluate("node=>node.inert"))
        date = self.panel.locator(".detail-date-scope > span").first
        date_top = date.bounding_box()["y"]
        coverage_top = page.locator("#comparisonCoverage").bounding_box()["y"]
        resolve()
        self.assertFalse(pager.evaluate("node=>node.inert"))
        self.assertAlmostEqual(date.bounding_box()["y"], date_top, delta=1)
        self.assertAlmostEqual(
            page.locator("#comparisonCoverage").bounding_box()["y"],
            coverage_top,
            delta=1,
        )

        hold()
        page.evaluate(
            "unifiedUI.publishScope(fixture.scope(7,'2024-02-05','2024-02-06'))"
        )
        expect_retained()
        expect(summary).to_contain_text("01.02.2024")
        resolve()
        expect(summary).to_contain_text("05.02.2024")

        hold()
        page.evaluate(
            "unifiedUI.publishScope({...fixture.scope(7,'2024-02-05','2024-02-06'),organizations:['Юг']})"
        )
        expect_retained()
        resolve()

        hold("unified_organization_work_window")
        page.locator("#refComparisonModes").get_by_role(
            "button", name="Подразделения"
        ).click()
        expect_retained()
        resolve()
        expect(summary).to_be_hidden()
        expect(page.locator("#kpis")).to_contain_text("Итоги по подразделениям")

        trends = page.locator("#comparisonDynamicsPlots")
        expect(trends.locator("table").first).to_be_visible()
        previous = trends.inner_text()
        hold("native_analysis_organization_trends")
        page.evaluate(
            "unifiedUI.publishScope(fixture.scope(7,'2024-02-07','2024-02-08'))"
        )
        page.wait_for_function("pendingComparison.reads.length > 0")
        self.assertEqual(trends.inner_text(), previous)
        self.assertTrue(trends.evaluate("node=>node.inert"))
        resolve()
        expect(trends).to_contain_text("07.02.2024")
        self.assertFalse(trends.evaluate("node=>node.inert"))

        page.evaluate(
            "unifiedUI.publishScope(fixture.scope(7,'2024-02-07','2024-02-08',[]))"
        )
        expect(self.panel).to_have_attribute("data-empty", "selection")
        expect(output.locator("table")).to_have_count(0)
        expect(trends.locator("table")).to_have_count(0)

    def test_switching_to_dynamics_retires_the_work_history(self):
        page = self.page
        page.evaluate("""() => {
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke = async (name,args) => {
                if (name !== 'native_analysis_work_timeline') return invoke(name,args);
                await new Promise(done => window.finishHistory = done);
                throw Error('Запоздавший ответ истории');
            };
        }""")
        details = page.locator("#analyticsDetails")
        self.panel.locator("#comparisonTable [data-history-entry]").first.click()
        page.wait_for_function("!!window.finishHistory")
        expect(details).to_be_visible()
        self.view.click()
        expect(details).to_be_hidden()
        page.evaluate("finishHistory()")
        expect(self.dynamic).to_be_visible()
        expect(details).not_to_contain_text("Запоздавший ответ истории")
        self.totals.click()
        expect(details).to_be_hidden()
        expect(self.totals).to_be_focused()

    def test_new_totals_do_not_show_contributions_for_the_previous_dates(self):
        page = self.page
        preview = self.panel.locator("#referenceContributionPreview")
        page.evaluate("""() => {
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke = async (name,args) => {
                if (name !== 'native_composition_page' || args.mode !== 'contributions')
                    return invoke(name,args);
                const wait = window.pauseContributions;
                if (wait) await wait;
                return {rows:[{key:'work:x',name:wait?'Новый вклад':'Прежний вклад',
                    base:20,current:30,delta:10,percent:50,contribution:100}],
                    total_rows:1,baseComplete:true,currentComplete:true};
            };
            unifiedUI.publishScope(fixture.scope(7,'2024-02-05','2024-02-06'));
        }""")
        expect(preview).to_contain_text("Прежний вклад")
        page.evaluate("""() => {
            window.pauseContributions = new Promise(done => window.finishContributions = done);
            unifiedUI.publishScope(fixture.scope(7,'2024-02-07','2024-02-08'));
        }""")
        expect(self.panel.locator("#referenceComparisonTotals")).to_contain_text("07.02.2024")
        self.assertNotIn("Прежний вклад", self.panel.inner_text())
        page.evaluate("finishContributions()")
        expect(preview).to_contain_text("Новый вклад")
        expect(preview).to_be_visible()

    def test_paired_calendars_keep_drafts_local_and_commit_one_read(self):
        page = self.page
        page.evaluate("""() => {
          const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
          window.pairReads={audit:[],quality:[]};
          __TAURI__.core.invoke=async(command,args)=>{
            if(command==='unified_quality_page'){
              pairReads.quality.push(args);
              return {issues:[],counts:{},periods:{},total:0};
            }
            if(command==='unified_management_page')return {rows:[],total:0,grouped:0};
            if(command==='unified_group_audit_page'){
              pairReads.audit.push(args);
              return {rows:[{name:'Работа А',active:null}],total:1,
                coverage:{complete:false,periods:7,missing:28},counts:{all:1,ungrouped:1}};
            }
            return invoke(command,args);
          };
        }""")
        dialog = page.locator(".period-calendar[open]")
        dates = dialog.locator(".cal-range input")
        start, end = dates.nth(0), dates.nth(1)
        confirm = dialog.locator(".cal-confirm")

        fold = common_filters(page)
        base = fold.locator("[data-base-start]")
        base.click()
        start.fill("2024-01-10")
        expect(end).to_have_value("2024-01-13")
        expect(dialog.locator("output")).to_contain_text("равная длительность")
        page.keyboard.press("Escape")
        expect(base).to_be_focused()
        expect(fold.locator("[data-apply-filters]")).to_be_disabled()

        page.locator("#refImport").click()
        page.locator("#unifiedUploadQuality").click()
        page.locator(".quality-extra-filters summary").click()
        page.wait_for_function("pairReads.quality.length>0")
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        trigger = page.locator("#qualityFromCalendar")
        trigger.press("Enter")
        self.assertEqual(errors, [])
        expect(dates).to_have_count(2)
        start.fill("2024-02-03")
        end.fill("2024-02-01")
        expect(confirm).to_be_disabled()
        expect(dialog.locator("output")).to_contain_text("позже")
        end.fill("2024-02-04")
        expect(confirm).to_be_enabled()
        self.assertEqual(page.evaluate("pairReads.quality.length"), 1)
        end.press("Enter")
        expect(dialog).to_have_count(0)
        expect(trigger).to_be_focused()
        self.assertEqual(page.evaluate("pairReads.quality.length"), 2)
        self.assertEqual(page.evaluate("[qualityFrom.value,qualityTo.value]"),
                         ["2024-02-03", "2024-02-04"])
        page.get_by_role("button", name="Очистить конец диапазона").press("Space")
        self.assertEqual(page.evaluate("[qualityFrom.value,qualityTo.value]"),
                         ["2024-02-03", ""])
        self.assertEqual(page.evaluate("pairReads.quality.length"), 3)

        # Confirming an untouched, open-ended filter cannot issue another read.
        last = page.locator("#qualityToCalendar")
        last.press("Space")
        expect(start).to_have_value("2024-02-03")
        expect(end).to_have_value("")
        end.press("Enter")
        expect(dialog).to_have_count(0)
        expect(last).to_be_focused()
        self.assertEqual(page.evaluate("pairReads.quality.length"), 3)
        last.press("Enter")
        start.fill("2024-02-29")
        end.fill("2024-02-29")
        expect(confirm).to_be_enabled()
        end.press("Escape")
        expect(last).to_be_focused()
        self.assertEqual(page.evaluate("[qualityFrom.value,qualityTo.value]"),
                         ["2024-02-03", ""])
        self.assertEqual(page.evaluate("pairReads.quality.length"), 3)
        last.press("Enter")
        start.fill("")
        end.fill("")
        expect(confirm).to_be_enabled()
        confirm.evaluate("(el) => {el.click(); el.click()}")
        expect(dialog).to_have_count(0)
        self.assertEqual(page.evaluate("[qualityFrom.value,qualityTo.value]"), ["", ""])
        self.assertEqual(page.evaluate("pairReads.quality.length"), 4)
        self.assertEqual(errors, [])

        page.locator("#refSettings").click()
        page.locator('.tool-tabs [data-section="groups"]').click()
        page.locator("#groupAuditPanel > summary").click()
        page.wait_for_function("pairReads.audit.length>0")
        before = page.evaluate("pairReads.audit.length")
        trigger = page.locator("#groupAuditToCalendar")
        trigger.click()
        expect(dialog.locator(".is-current input")).to_have_attribute("aria-label", "Конец диапазона")
        start.fill("2024-02-02")
        end.fill("2024-02-03")
        self.assertEqual(page.evaluate("pairReads.audit.length"), before)
        confirm.click()
        expect(trigger).to_be_focused()
        self.assertEqual(page.evaluate("pairReads.audit.length"), before + 1)
        self.assertEqual(page.evaluate("[groupAuditFrom.value,groupAuditTo.value]"),
                         ["2024-02-02", "2024-02-03"])
        trigger.click()
        end.fill("2024-02-04")
        dialog.get_by_role("button", name="Отмена", exact=True).click()
        self.assertEqual(page.evaluate("pairReads.audit.length"), before + 1)
        self.assertEqual(page.evaluate("groupAuditTo.value"), "2024-02-03")

    def test_extra_metric_range_updates_both_fields_with_one_change(self):
        page = self.page
        page.locator("#refImport").click()
        page.locator("#uploadSourceFolder").click(timeout=5000)
        page.locator("#additionalMetrics > summary").click(timeout=5000)
        page.evaluate("""() => {
            window.metricRanges = [];
            for(const input of [metricKindFrom,metricKindTo])
              input.addEventListener('change',()=>metricRanges.push([metricKindFrom.value,metricKindTo.value]));
        }""")
        trigger = page.locator("#metricKindToCalendar")
        trigger.press("Enter")
        dialog = page.locator(".period-calendar[open]")
        dates = dialog.locator(".cal-range input")
        expect(dates).to_have_count(2)
        dates.nth(0).fill("2024-02-28")
        dates.nth(1).fill("2024-02-29")
        self.assertEqual(page.evaluate("metricRanges"), [])
        dates.nth(0).press("Enter")
        expect(trigger).to_be_focused()
        self.assertEqual(page.evaluate("metricRanges"), [["2024-02-28", "2024-02-29"]])
        expect(page.locator("#metricKindStatus")).to_contain_text("Проверьте файл заново")

        clear = dialog.get_by_role("button", name="Очистить дату", exact=True)
        trigger.press("Enter")
        expect(clear).to_be_visible()
        clear.click()
        expect(dates.nth(0)).to_have_value("2024-02-28")
        expect(dates.nth(1)).to_have_value("")
        dialog.get_by_role("button", name="Отмена", exact=True).click()
        expect(page.locator("#metricKindTo")).to_have_value("2024-02-29")
        self.assertEqual(page.evaluate("metricRanges.length"), 1)
        for boundary, result in [("From", ["", "2024-02-29"]), ("To", ["", ""])]:
            page.locator(f"#metricKind{boundary}Calendar").click()
            clear.click()
            dialog.get_by_role("button", name="Подтвердить", exact=True).click()
            self.assertEqual(page.evaluate("[metricKindFrom.value,metricKindTo.value]"), result)

    def check_delayed_filter(self, button, command, retained, selected):
        page = self.page
        def positions():
            return button.evaluate("""n => [...n.parentElement.querySelectorAll('button,select')].map(item=>{
                const b=item.getBoundingClientRect();
                return [b.x,b.y,b.width,b.height];
            })""")

        page.evaluate("""command => {
            window.pauseFilter = new Promise(done => window.finishFilter = done);
            window.filterCommand = command;
            window.filterWaiting = false;
        }""", command)
        button.evaluate("""async node => {
            node.scrollIntoView({block:'center',behavior:'instant'});
            await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
        }""")
        start = positions()
        button.click()
        page.wait_for_function("window.filterWaiting")
        try:
            self.assertTrue(button.is_visible(), command)
            self.assertTrue(retained.is_visible(), command)
            self.assertTrue(retained.evaluate("n=>!!n.closest('[inert]')"))
            during = positions()
        finally:
            page.evaluate("filterCommand=null;finishFilter()")
        expect(button).to_have_attribute("aria-pressed", str(selected).lower())
        expect(button).to_be_focused()
        expect(retained).to_be_visible()
        self.assertFalse(retained.evaluate("n=>!!n.closest('[inert]')"))
        for observed in (during, positions()):
            for old, new in zip(start, observed, strict=True):
                for a, b in zip(old, new, strict=True):
                    self.assertAlmostEqual(a, b, delta=1, msg=(start, observed))

    def install_delayed_filters(self):
        self.page.evaluate("""() => {
            const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke=async (cmd,args)=>{
                if (cmd === window.failFilter) throw Error('Не удалось обновить выборку');
                if (cmd === window.filterCommand) {
                    window.filterWaiting = true;
                    await window.pauseFilter;
                }
                if(cmd==='unified_quality_page')return {issues:[{report_id:1,kind:'invalid',
                    date:'2024-02-01',reason:'Неверная сумма',organization:'Юг'}],
                    counts:{invalid:1},total:1,periods:{}};
                if(cmd==='unified_management_page')return {rows:[],total:0,grouped:0};
                if(cmd==='unified_group_audit_page')return {rows:[{name:'Работа А',active:null,members:1}],
                    total:1,coverage:{complete:false,periods:7,missing:28},counts:{all:1,ungrouped:1}};
                return invoke(cmd,args);
            };
        }""")

    def test_group_audit_keeps_the_filter_bar_during_a_delayed_switch(self):
        page = self.page
        self.install_delayed_filters()
        page.locator("#refSettings").click()
        page.locator('.tool-tabs [data-section="groups"]').click()
        page.locator("#groupAuditPanel > summary").click()
        switch = page.locator(".audit-filters button", has_text="Группы без выполнений")
        table = page.locator("#groupAuditPanel table.audit-table")
        expect(table).to_be_visible()
        for width in (1440, 960, 720):
            page.set_viewport_size({"width": width, "height": 840})
            for selected in (True, False):
                self.check_delayed_filter(switch, "unified_group_audit_page", table, selected)
                expect(table).to_have_attribute("data-audit-kind", "groups" if selected else "works")
                self.assertEqual(page.locator("#groupAuditActivity").is_disabled(), selected)
        page.evaluate("window.failFilter='unified_group_audit_page'")
        switch.click()
        expect(page.locator("#groupAuditError")).to_be_visible()
        expect(table).to_have_count(0)
        expect(page.locator("#groupAuditExportCsv")).to_have_count(0)
        page.evaluate("window.failFilter=null")
        page.locator("#groupAuditRetry").click()
        expect(table).to_have_attribute("data-audit-kind", "groups")

    def test_quality_categories_remain_in_place_until_the_filter_has_loaded(self):
        page = self.page
        self.install_delayed_filters()
        page.locator("#refImport").click()
        page.locator("#unifiedUploadQuality").click()
        category = page.locator('#qualityCategories [data-category="invalid"]')
        table = page.locator("#qualityTable table").first
        expect(table).to_be_visible()
        for width in (1440, 960, 720):
            page.set_viewport_size({"width": width, "height": 840})
            for selected in (True, False):
                self.check_delayed_filter(category, "unified_quality_page", table, selected)
                expect(page.locator("#qualityType")).to_have_value("invalid" if selected else "all")
        page.evaluate("window.failFilter='unified_quality_page'")
        category.click()
        expect(page.locator("#qualitySummary")).to_contain_text("Не удалось прочитать замечания")
        expect(table).to_have_count(0)
        expect(page.locator("#qualityExportCsv")).to_have_count(0)
        page.evaluate("window.failFilter=null")
        page.locator("#qualityReset").click()
        expect(table).to_be_visible()

    def test_report_and_group_controls_align_without_extra_frames(self):
        page = self.page
        page.set_viewport_size({"width": 1920, "height": 1080})
        page.evaluate("""() => {
            const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke=async(command,args)=>{
                if(command==='unified_quality_page')return {issues:[],counts:{},total:0};
                if(command==='unified_management_page')return {rows:[],total:0,grouped:0};
                if(command==='unified_group_audit_page')return {rows:[{name:'Работа А',active:null}],total:1,
                    coverage:{complete:false,periods:7,missing:28},counts:{all:1,ungrouped:1}};
                return invoke(command,args);
            };
        }""")
        page.locator("#refImport").click()
        examples = page.locator("#uploadStructureExamples")
        heading = examples.locator("h3").bounding_box()
        cards = examples.locator(".upload-structure-example")
        self.assertGreaterEqual(
            cards.first.bounding_box()["y"] - heading["y"] - heading["height"], 8
        )
        self.assertEqual(
            cards.first.locator(".upload-layout-diagram").evaluate(
                "node=>getComputedStyle(node).overflow"
            ),
            "hidden",
        )

        page.locator("#unifiedUploadQuality").click()
        for width in (1001, 1028, 1366, 1920):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 1080})
                controls = [
                    page.locator(selector).bounding_box()
                    for selector in (
                        "#qualitySourceButtons",
                        "#qualityPeriodCalendar",
                        "#qualityOrg",
                        "#qualityType",
                    )
                ]
                for field in controls[1:]:
                    self.assertAlmostEqual(field["y"], controls[0]["y"], delta=1)
                    self.assertAlmostEqual(
                        field["height"], controls[0]["height"], delta=1
                    )
                self.assertLessEqual(
                    page.evaluate("document.documentElement.scrollWidth"), width
                )
        period = page.locator("#qualityPeriodCalendar")
        period.focus()
        page.keyboard.press("Shift+Tab")
        page.keyboard.press("Tab")
        expect(period).to_be_focused()
        self.assertTrue(period.evaluate("node=>node.matches(':focus-visible')"))

        page.locator(".quality-extra-filters summary").click()
        for width in (720, 1001, 1320, 1920):
            page.set_viewport_size({"width": width, "height": 900})
            self.assertTrue(page.locator("#qualityHeading ~ .extended-filters").evaluate("""node=>{
              const rects=[...node.querySelectorAll('input,select,button')].filter(n=>n.offsetWidth>5)
                .map(n=>n.getBoundingClientRect());
              return rects.length>=10&&rects.every(r=>r.left>=0&&r.right<=innerWidth);
            }"""), width)
        self.assertTrue(page.evaluate("""()=>{
          const fields=[qualitySearch,qualityReportSource,qualityFromCalendar,qualityToCalendar];
          return fields.every(n=>Math.abs(n.offsetHeight-fields[0].offsetHeight)<=1&&
            Math.abs(n.getBoundingClientRect().top-fields[0].getBoundingClientRect().top)<=1);
        }"""))
        page.locator("#refSettings").click()
        page.locator('.tool-tabs [data-section="groups"]').click()
        page.locator("#groupAuditPanel > summary").click()
        toolbar = page.locator("#groupAuditPanel .audit-tools")
        expect(toolbar).to_be_visible()
        coverage = page.locator("#groupAuditCoverage")
        expect(coverage).to_contain_text("Неполные данные")
        self.assertGreaterEqual(
            toolbar.bounding_box()["y"]
            - coverage.bounding_box()["y"]
            - coverage.bounding_box()["height"],
            8,
        )
        self.assertTrue(page.evaluate("""()=>{
          const fields=[groupAuditFromCalendar,groupAuditToCalendar,workSearch];
          return fields.every(n=>Math.abs(n.offsetHeight-fields[0].offsetHeight)<=1&&
            Math.abs(n.getBoundingClientRect().top-fields[0].getBoundingClientRect().top)<=1);
        }"""))
        flt = toolbar.locator(".audit-filters")
        boxes = [
            node.bounding_box()
            for node in [
                flt.get_by_role("button").first,
                flt.get_by_role("combobox"),
                flt.get_by_role("button").last,
            ]
        ]
        bottoms = [box["y"] + box["height"] for box in boxes]
        self.assertLessEqual(max(bottoms) - min(bottoms), 1)
        self.assertAlmostEqual(boxes[0]["height"], boxes[1]["height"], delta=1)
        expect(toolbar.get_by_role("button", name="Назначить группу…")).to_be_disabled()
        for width in (960, 1920):
            page.set_viewport_size({"width": width, "height": 1080})
            self.assertLessEqual(
                page.evaluate("document.documentElement.scrollWidth"), width
            )

    def test_widescreen_uses_two_thirds_of_previous_side_margins(self):
        for width, height in ((1920, 1080), (2560, 1440)):
            with self.subTest(width=width):
                self.page.set_viewport_size({"width": width, "height": height})
                check_widescreen_margins(self.page)

    def test_sidebar_shift_buttons_fit_and_move_period(self):
        page = self.page
        page.locator("#refSettings").click()
        page.locator("#appearanceFilterPlacement").check()
        page.locator("#backBtn").click()

        for theme in ("light", "dark"):
            page.locator("#appearanceTheme").select_option(theme, force=True)
            expect(page.locator("#refRoot")).to_have_attribute("data-theme", theme)
            for width in (2120, 2600):
                with self.subTest(theme=theme, width=width):
                    page.set_viewport_size({"width": width, "height": 530})
                    check_sidebar_shift_labels(page)
                    fold = common_filters(page)
                    forward = fold.get_by_role(
                        "button", name="Сдвинуть вперёд на 4 дн."
                    )
                    back = fold.get_by_role("button", name="Сдвинуть назад на 4 дн.")
                    expect(fold.locator("[data-shift-caption]")).to_have_text(
                        "Сдвиг на 4 дня"
                    )
                    forward.click()
                    apply_filter_edits(page)
                    self.assertEqual(
                        page.evaluate("referenceFilters.scope.from"), "2024-02-05"
                    )
                    forward.focus()
                    page.keyboard.press("Shift+Tab")
                    expect(back).to_be_focused()
                    page.keyboard.press("Enter")
                    apply_filter_edits(page)
                    self.assertEqual(
                        page.evaluate("referenceFilters.scope.from"), "2024-02-01"
                    )

                    forward.press("Space")
                    apply_filter_edits(page)
                    self.assertEqual(
                        page.evaluate("referenceFilters.scope.from"), "2024-02-05"
                    )
                    back.click()
                    apply_filter_edits(page)
                    self.assertEqual(
                        page.evaluate("referenceFilters.scope.from"), "2024-02-01"
                    )

    def test_sidebar_date_labels_fit_and_applied_dates_survive_top_fallback(self):
        page = self.page
        page.locator("#refSettings").click()
        page.locator("#appearanceFilterPlacement").check()
        page.locator("#backBtn").click()

        def committed_dates():
            return page.evaluate("""() => {
                const {from, to, baseFrom, baseTo} = referenceFilters.scope;
                return [baseFrom, baseTo, from, to];
            }""")

        for theme, day in (("light", 5), ("dark", 7)):
            page.locator("#appearanceTheme").select_option(theme, force=True)
            expect(page.locator("#refRoot")).to_have_attribute("data-theme", theme)
            for width, offset in ((2120, 0), (2600, 1)):
                with self.subTest(theme=theme, width=width):
                    page.set_viewport_size({"width": width, "height": 530})
                    fold = common_filters(page)
                    self.assertAlmostEqual(
                        fold.bounding_box()["width"],
                        206 if width == 2120 else 266,
                        delta=1,
                    )
                    check_sidebar_date_labels(page)
                    start = fold.locator('[data-date="start"]')
                    end = fold.locator('[data-date="end"]')
                    start.focus()
                    page.keyboard.press("Tab")
                    expect(end).to_be_focused()
                    page.keyboard.press("Enter")
                    dialog = page.locator("dialog.period-calendar[open]")
                    expect(dialog).to_be_visible()
                    page.keyboard.press("Escape")
                    expect(dialog).to_have_count(0)
                    expect(end).to_be_focused()

                    before = committed_dates()
                    target = f"2024-02-0{day + offset}"
                    choose_calendar_date(page, end, target)
                    self.assertEqual(committed_dates(), before)
                    apply = fold.get_by_role("button", name="Применить", exact=True)
                    fold.get_by_role("button", name="Сбросить", exact=True).focus()
                    page.keyboard.press("Tab")
                    expect(apply).to_be_focused()
                    expect(apply).to_be_enabled()
                    check_sidebar_date_labels(page)
                    if theme == "light":
                        apply.click()
                    else:
                        page.keyboard.press("Enter")
                    self.assertEqual(committed_dates()[-1], target)

        dates = committed_dates()
        page.set_viewport_size({"width": 1920, "height": 1080})
        for scale in ("80", "90", "standard"):
            page.locator("#refSettings").click()
            page.locator(f'input[name="appearanceSizeChoice"][value="{scale}"]').check()
            expect(page.locator("#appearanceFilterPlacement")).to_be_checked()
            page.locator("#backBtn").click()
            fold = common_filters(page)
            self.assertFalse(page.evaluate("referenceFilters.atSide()"))
            expect(fold.locator(".report-dates .date-field-trigger")).to_have_text(
                [".".join(reversed(value.split("-"))) for value in dates]
            )
            self.assertEqual(committed_dates(), dates)

    def test_point_table_keeps_period_and_object_together_while_scrolling(self):
        self.view.click()
        self.dynamic.get_by_role("button", name="Таблица точек", exact=True).click()
        table = self.dynamic.locator(".metric-table:visible table").first
        expect(table).to_be_visible()
        for width in (720, 1000, 1440):
            with self.subTest(width=width):
                self.page.set_viewport_size({"width": width, "height": 900})
                expect(table.locator("tbody tr").first).to_contain_text("Альфа")
                positions = table.evaluate("""async table => {
                    const scroll = table.closest('.table-scroll');
                    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
                    const cells = [...table.tHead.rows[0].cells, ...table.tBodies[0].rows[0].cells];
                    const count = table.tHead.rows[0].cells.length;
                    const left = () => [0,1,count,count+1].map(i=>cells[i].getBoundingClientRect().left);
                    scroll.scrollLeft = 0;
                    await frame();
                    const before = left(), width = scroll.clientWidth;
                    scroll.scrollLeft = scroll.scrollWidth;
                    await frame();
                    const right = cells[count+1].getBoundingClientRect().right - before[0];
                    const last = cells.at(-1).getBoundingClientRect();
                    return {before, after:left(), distance:scroll.scrollLeft, width, right,
                        room:last.left - before[0] - right, connected:table.isConnected};
                }""")
                self.assertTrue(positions["connected"], positions)
                if width == 720:
                    self.assertGreater(positions["distance"], 10, positions)
                for start, end in zip(
                    positions["before"], positions["after"], strict=True
                ):
                    self.assertAlmostEqual(start, end, delta=1, msg=positions)
                self.assertGreaterEqual(positions["room"], -1, positions)
                self.assertLess(positions["right"], positions["width"] * 0.7, positions)

    def test_comparison_switch_stays_under_the_pointer_in_both_modes(self):
        switch = self.panel.get_by_role("group", name="Представление сравнения периодов")
        modes = self.panel.locator("#refComparisonModes")
        expect(self.panel.get_by_text("Изменить базу сравнения", exact=True)).to_have_count(0)
        buttons = (self.totals, self.view)
        metrics = self.panel.locator("#comparisonMetrics")
        settings = self.panel.locator(".period-dynamics-settings")
        expect(metrics).to_be_visible()
        for width in (1440, 1920, 720):
            with self.subTest(width=width):
                self.page.set_viewport_size({"width": width, "height": 900})
                switch.evaluate("n => n.scrollIntoView({block:'center', behavior:'instant'})")
                left, right = switch.bounding_box(), modes.bounding_box()
                if width >= 1440:
                    self.assertLess(left["x"] + left["width"], right["x"])
                    self.assertAlmostEqual(left["y"], right["y"], delta=1)
                else:
                    self.assertLessEqual(left["y"], right["y"] + 1)
                before = [button.bounding_box() for button in buttons]
                observations = []
                for target, shown, hidden in (
                    (self.view, settings, metrics),
                    (self.totals, metrics, settings),
                ):
                    target.click()
                    expect(target).to_be_focused()
                    expect(target).to_have_attribute("aria-pressed", "true")
                    expect(shown).to_be_visible()
                    expect(hidden).to_be_hidden()
                    observations.append([button.bounding_box() for button in buttons])
                for after in observations:
                    for original, current in zip(before, after, strict=True):
                        for edge in ("x", "y", "width", "height"):
                            self.assertAlmostEqual(
                                original[edge], current[edge], delta=1, msg=(edge, before, after)
                            )

    def test_comparison_modes_keep_both_switches_and_metrics_in_place(self):
        modes = self.panel.locator("#refComparisonModes")
        periods = modes.get_by_role("button", name="Периоды", exact=True)
        organizations = modes.get_by_role("button", name="Подразделения", exact=True)
        targets = (self.totals, self.view, periods, organizations, self.panel.locator("#comparisonMetrics"))
        for width in (1440, 720):
            with self.subTest(width=width):
                self.page.set_viewport_size({"width": width, "height": 950})
                periods.evaluate("n=>n.scrollIntoView({block:'center',behavior:'instant'})")
                start = [item.bounding_box() for item in targets]
                for button in (organizations, periods):
                    button.click()
                    expect(button).to_be_focused()
                    expect(button).to_have_attribute("aria-pressed", "true")
                    expect(self.panel.locator("#comparisonTable")).to_have_attribute("aria-busy", "false")
                    self.assertEqual(self.view.is_disabled(), button == organizations)
                    base = self.panel.locator(".detail-date-scope > span").nth(1)
                    self.assertEqual(base.is_visible(), button == periods)
                    for target, old in zip(targets, start, strict=True):
                        new = target.bounding_box()
                        for edge in ("x", "y", "width", "height"):
                            self.assertAlmostEqual(old[edge], new[edge], delta=1, msg=(old, new))

    def test_period_metric_choices_stay_in_place_in_both_views(self):
        totals = self.panel.locator("#comparisonMetrics .multi-choice")
        metric = self.panel.get_by_role("group", name="Показатель динамики")
        choices = metric.get_by_role("button")
        lines = self.panel.get_by_role("group", name="Линии", exact=True)

        def positions(options):
            expect(options).to_have_text(["Сумма", "Количество", "Сумма / количество"])
            return options.evaluate_all("""items => items.map(item => {
                const r = item.getBoundingClientRect();
                return [r.x, r.y, r.width, r.height];
            })""")

        for width in (1440, 720):
            with self.subTest(width=width):
                self.page.set_viewport_size({"width": width, "height": 900})
                self.view.evaluate("n => n.scrollIntoView({block:'center',behavior:'instant'})")
                before = positions(totals)
                self.view.press("Enter")
                expect(metric).to_be_visible()
                observed = [positions(choices)]
                for option in ("Периоды", "Подразделения"):
                    self.page.keyboard.press("Tab")
                    expect(self.panel.locator("#refComparisonModes").get_by_role(
                        "button", name=option, exact=True
                    )).to_be_focused()
                self.page.keyboard.press("Tab")
                tab_reached_metric = choices.first.evaluate("n => n === document.activeElement")
                step = self.panel.get_by_role("group", name="Шаг динамики")
                original_step = step.bounding_box()
                lines.get_by_role("button", name="Подразделения").click()
                composition = self.panel.get_by_label("Состав показателя")
                expect(composition).to_be_visible()
                for value in ("selected", "all"):
                    composition.select_option(value)
                    current_step = step.bounding_box()
                    for edge in ("x", "y", "width", "height"):
                        self.assertAlmostEqual(original_step[edge], current_step[edge], delta=1)
                metric.get_by_role("button", name="Количество", exact=True).click()
                observed.append(positions(choices))
                lines.get_by_role("button", name="Работы и группы").click()
                self.totals.click()
                expect(totals.first).to_be_visible()
                observed.append(positions(totals))
                for after in observed:
                    for old, new in zip(before, after, strict=True):
                        for a, b in zip(old, new, strict=True):
                            self.assertAlmostEqual(a, b, delta=1, msg=(before, after))
                self.assertTrue(tab_reached_metric)

    def test_back_to_totals_keeps_results_until_the_refresh_finishes(self):
        page = self.page
        summary = self.panel.locator("#referenceComparisonTotals table")
        table = self.panel.locator("#comparisonTable")
        pager = self.panel.locator("#comparisonTable + .sql-pager")
        status = self.panel.locator("#comparisonUpdateStatus")
        expect(summary).to_be_visible()
        expect(status).to_have_attribute("data-pending", "false")
        first = summary.inner_text()
        self.view.click()
        expect(self.dynamic.locator("svg .chart-series").first).to_be_visible()
        expect(summary).to_be_hidden()
        expect(table).to_be_hidden()
        expect(pager).to_be_hidden()
        page.evaluate("""() => {
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke = async (command, args) => {
                if (command === 'unified_comparison_window' && !periodDynamics.active())
                    await new Promise(resolve => window.finishTotals = resolve);
                return invoke(command, args);
            };
        }""")
        self.totals.click()
        page.wait_for_function("typeof finishTotals === 'function'")
        self.assertTrue(summary.is_visible())
        self.assertEqual(summary.inner_text(), first)
        self.assertTrue(table.locator("table").first.is_visible())
        self.assertTrue(table.evaluate("node => node.inert"))
        self.assertTrue(pager.is_visible())
        self.assertTrue(pager.evaluate("node => node.inert"))
        expect(status).to_have_text("Обновление сравнения…")
        expect(page.locator("#appActivity")).to_be_hidden()
        position = summary.bounding_box()
        page.evaluate("finishTotals()")
        expect(status).to_be_empty()
        expect(table).to_have_attribute("aria-busy", "false")
        self.assertFalse(table.evaluate("node => node.inert"))
        self.assertFalse(pager.evaluate("node => node.inert"))
        self.assertAlmostEqual(summary.bounding_box()["y"], position["y"], delta=1)
        expect(self.totals).to_be_focused()

        # Applying a new period in the graph must not restore a previous table
        # under the new dates, even if the database revision stayed the same.
        page.evaluate("window.finishTotals = null")
        self.view.click()
        expect(self.dynamic).to_have_attribute("aria-busy", "false")
        page.evaluate("unifiedUI.publishScope(fixture.scope(7,'2024-02-05','2024-02-06'))")
        expect(self.dynamic).to_contain_text("05.02.2024")
        self.totals.click()
        page.wait_for_function("typeof finishTotals === 'function'")
        self.assertFalse(summary.is_visible())
        self.assertFalse(table.locator("table").first.is_visible())
        page.evaluate("finishTotals()")
        expect(summary).to_contain_text("05.02.2024")

    def test_comparison_keeps_scroll_and_local_status_while_the_graph_is_loading(self):
        page = self.page
        expect(self.panel.locator("#comparisonTable table").first).to_be_visible()
        # Enter through the compact tabs, then use the rail in a taller window.
        page.set_viewport_size({"width": 720, "height": 650})
        page.locator('#analyticsTabs [data-section="comparison"]').click()
        page.set_viewport_size({"width": 1440, "height": 1060})
        page.locator('[data-page="comparison"][data-section="comparison"]:visible').first.click()
        page.evaluate("""() => {
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke = async (command, args) => {
                if (command === 'native_analysis_work_timelines' && !window.finishTimeline)
                    await new Promise(resolve => window.finishTimeline = resolve);
                return invoke(command, args);
            };
        }""")
        expect(self.view).to_be_in_viewport()
        position = self.view.bounding_box()
        scroll = page.evaluate("scrollY")
        self.view.press("Enter")
        page.wait_for_function("typeof finishTimeline === 'function'")
        expect(self.panel.locator("#referenceComparisonTotals table")).to_be_visible()
        status = page.locator("#comparisonUpdateStatus")
        expect(status).to_have_text("Обновление сравнения…")
        expect(page.locator("#appActivity")).to_be_hidden()
        expect(self.view).to_be_focused()
        self.assertAlmostEqual(page.evaluate("scrollY"), scroll, delta=1)
        for edge in ("x", "y"):
            self.assertAlmostEqual(self.view.bounding_box()[edge], position[edge], delta=1)
        page.evaluate("finishTimeline()")
        expect(self.dynamic.locator("svg .chart-series").first).to_be_visible()
        expect(self.panel.locator("#referenceComparisonTotals")).to_be_hidden()
        expect(status).to_be_empty()
        self.assertAlmostEqual(self.view.bounding_box()["y"], position["y"], delta=1)
        self.totals.click()
        expect(status).to_have_attribute("data-pending", "false")
        page.evaluate("window.finishTimeline=null")
        self.view.click()
        page.wait_for_function("typeof finishTimeline === 'function'")
        series = self.dynamic.locator("svg .chart-series").first
        self.assertTrue(series.is_visible())
        self.assertTrue(series.evaluate("node=>Boolean(node.closest('[inert]'))"))
        page.evaluate("finishTimeline()")
        expect(self.dynamic).to_have_attribute("aria-busy", "false")
        self.assertFalse(series.evaluate("node=>Boolean(node.closest('[inert]'))"))

    def test_dynamics_view_switch_keeps_the_same_gap_above_lines_and_points(self):
        self.view.click()
        switch = self.dynamic.get_by_role("group", name="Отображение динамики")
        for width in (1440, 720):
            self.page.set_viewport_size({"width": width, "height": 900})
            for name, selector in [
                ("Линии", ".metric-plot"),
                ("Таблица точек", ".metric-table"),
            ]:
                with self.subTest(width=width, view=name):
                    switch.get_by_role("button", name=name, exact=True).click()
                    content = self.dynamic.locator(selector).first
                    expect(content).to_be_visible()
                    box = switch.bounding_box()
                    gap = content.bounding_box()["y"] - box["y"] - box["height"]
                    self.assertAlmostEqual(gap, 12, delta=1)

    def test_dynamics_opens_work_picker_but_waits_for_applied_filters(self):
        self.page.evaluate("() => referenceFilters.setWorks(true, [])")
        self.view.click()
        guide = self.dynamic.locator(".period-dynamics-guide")
        status = guide.get_by_role("status")
        expect(status).to_contain_text("Сейчас выбраны все работы")
        expect(status).to_contain_text("отметьте хотя бы одну работу или группу")
        expect(status).to_contain_text("две линии — по одной за каждый период")
        expect(status).to_contain_text("«Снять выбор», отметьте нужные строки")
        expect(status).to_contain_text("«Готово». Затем в общих фильтрах нажмите «Применить»")
        expect(self.dynamic.get_by_role("button", name="Повторить загрузку")).to_be_hidden()
        for width in (720, 1440):
            self.page.set_viewport_size({"width": width, "height": 900})
            self.assertTrue(guide.evaluate("""el => [el, ...el.querySelectorAll('button, p, h3')]
                .every(n => n.scrollWidth <= n.clientWidth + 1 && n.scrollHeight <= n.clientHeight + 1)"""))

        guide.get_by_role("button", name="Выбрать работы и группы").press("Enter")
        sheet = self.page.locator("#sheet")
        sheet.get_by_role("button", name="Снять выбор", exact=True).click()
        sheet.get_by_role("checkbox", name="Альфа", exact=True).check()
        sheet.get_by_role("button", name="Готово", exact=True).click()
        expect(guide).to_be_visible()
        self.assertTrue(self.page.evaluate("referenceFilters.scope.allNames"))
        grids = "fixture.calls.filter(c => c.command === 'native_dynamics_grid').length"
        self.assertEqual(self.page.evaluate(grids), 0)
        apply_filter_edits(self.page, required=True)
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_text(
            ["Альфа · Базовый", "Альфа · Анализируемый"]
        )
        self.assertEqual(self.page.evaluate(grids), 1)
        expect(guide).to_be_hidden()

    def test_dynamics_all_works_shortcut_changes_only_local_lines_and_composition(self):
        self.page.evaluate("() => referenceFilters.setWorks(true, [])")
        self.view.click()
        before = self.page.evaluate("referenceFilters.scope")
        by_org = self.dynamic.get_by_role("button", name="Показать все работы по подразделениям")
        legend = self.dynamic.locator(".chart-legend [data-period-role]")
        by_org.press("Enter")
        expect(legend).to_have_count(6)
        composition = self.panel.get_by_label("Состав показателя", exact=True)
        composition.select_option("selected")
        expect(self.dynamic.get_by_role("status")).to_contain_text("по отмеченным работам")
        by_org.click()
        expect(composition).to_have_value("all")
        expect(legend).to_have_count(6)
        self.assertEqual(self.page.evaluate("referenceFilters.scope"), before)

    def test_dynamics_does_not_offer_all_works_for_empty_selection_or_exclusions(self):
        self.page.evaluate("() => referenceFilters.setWorks(false, [])")
        self.view.click()
        note = self.dynamic.get_by_role("status")
        by_org = self.dynamic.get_by_role("button", name="Показать все работы по подразделениям")
        expect(note).to_contain_text("Не выбрано ни одной работы или группы")
        expect(note).not_to_contain_text("Снять выбор")
        expect(by_org).to_be_hidden()
        self.page.evaluate("() => referenceFilters.setWorks(true, [], false, false, ['group:g'])")
        expect(note).to_contain_text("только исключения")
        expect(note).to_contain_text("Снять выбор")
        expect(by_org).to_be_hidden()

    def test_dynamics_empty_departments_keep_dates_and_open_department_picker(self):
        self.view.click()
        legend = self.dynamic.locator(".chart-legend [data-period-role]")
        expect(legend).to_have_count(8)
        self.page.evaluate("() => referenceFilters.setOrganizations([])")
        expect(self.dynamic.get_by_role("status")).to_contain_text("хотя бы одно подразделение")
        expect(legend).to_have_count(0)
        dates = self.panel.locator(".detail-date-scope")
        expect(dates).to_contain_text("01.02.2024 — 04.02.2024")
        expect(dates).to_contain_text("01.01.2024 — 04.01.2024")
        lines = self.panel.get_by_role("group", name="Линии", exact=True)
        composition = self.panel.get_by_label("Состав показателя", exact=True)
        lines.get_by_role("button", name="Подразделения", exact=True).click()
        expect(composition).to_be_visible()
        lines.get_by_role("button", name="Работы и группы", exact=True).click()
        expect(composition).to_be_hidden()
        self.dynamic.get_by_role("button", name="Выбрать подразделения").click()
        sheet = self.page.locator("#sheet")
        sheet.get_by_role("checkbox", name="Север", exact=True).check()
        sheet.get_by_role("button", name="Применить", exact=True).click()
        self.assertEqual(self.page.evaluate("referenceFilters.scope.organizations"), [])
        apply_filter_edits(self.page, required=True)
        expect(legend).to_have_count(8)
        self.assertEqual(self.page.evaluate("referenceFilters.scope.organizations"), ["Север"])
        expect(self.dynamic.locator(".period-dynamics-guide")).to_be_hidden()

    def test_dynamics_does_not_guide_to_stale_filters_during_failed_period_read(self):
        self.view.click()
        self.page.evaluate("() => referenceFilters.setOrganizations([])")
        guide = self.dynamic.locator(".period-dynamics-guide")
        expect(guide).to_contain_text("Не выбрано ни одного подразделения")
        self.page.evaluate("""() => {
            const workspace = window.sharedWorkspace;
            window.sharedWorkspace = {...workspace, state:{...workspace.state, daily_source_filters:true}};
            const invoke = __TAURI__.core.invoke.bind(__TAURI__.core);
            __TAURI__.core.invoke = async (command, args) => {
                if (command !== 'native_daily_bounds') return invoke(command, args);
                await new Promise(resolve => window.endBounds = resolve);
                throw Error('Ошибка чтения периодов');
            };
            window.changeScope = referenceFilters.setOrganizations(['Север']);
        }""")
        self.page.wait_for_function("typeof window.endBounds === 'function'")
        expect(guide).to_be_hidden()
        dates = self.panel.locator(".detail-date-scope")
        expect(dates).not_to_contain_text("Нет выбранного периода")
        self.page.evaluate("async () => { endBounds(); await changeScope; }")
        expect(guide).to_be_hidden()
        expect(dates).to_contain_text("Не удалось загрузить периоды")
        expect(dates).to_contain_text("«Повторить загрузку периодов»")
        expect(common_filters(self.page).locator("[data-retry-periods]")).to_be_enabled()

    def test_dynamics_group_captions_share_a_baseline(self):
        self.view.click()
        self.panel.get_by_role("group", name="Линии", exact=True).get_by_role(
            "button", name="Подразделения"
        ).click()
        expect(self.panel.get_by_label("Состав показателя")).to_be_visible()
        captions = self.panel.locator(
            ".period-dynamics-settings :is(.analysis-choice-caption,legend):visible"
        ).evaluate_all("""nodes=>nodes.map(n=>{
          const r=n.getBoundingClientRect();return [r.top,r.bottom];
        })""")
        self.assertEqual(len(captions), 4)
        for edge in zip(*captions):
            self.assertLessEqual(max(edge) - min(edge), 1, captions)

    def test_comparison_paths_legends_csv_print_widths_and_return_to_totals(self):
        expect(self.totals).to_have_attribute("aria-pressed", "true")
        expect(self.panel.locator("#comparisonTable table").first).to_be_visible()
        expect(self.dynamic).to_be_hidden()
        self.screenshot("totals.png")
        self.view.focus()
        self.page.keyboard.press("Enter")
        expect(self.view).to_be_focused()
        legend = self.dynamic.locator(".chart-legend")
        expect(legend.locator("[data-period-role]")).to_have_count(8)
        expect(legend.locator('[data-period-role="before"]').first).to_contain_text(
            "Базовый"
        )
        expect(legend.locator('[data-period-role="after"]').first).to_contain_text(
            "Анализируемый"
        )
        expect(
            self.dynamic.locator('svg .chart-series[data-period-role="before"]').first
        ).to_have_attribute("stroke-dasharray", "6 4")
        expect(
            self.dynamic.locator('svg .chart-series[data-period-role="after"]').first
        ).to_have_attribute("stroke-dasharray", "none")
        expect(self.dynamic.locator('svg [data-period-point="before"]')).to_have_count(
            4
        )
        expect(self.dynamic.locator("svg .chart-period-labels")).to_contain_text(
            "День 1"
        )
        expect(self.dynamic).to_contain_text("Пропуски не считаются нулями")
        self.assertEqual(
            self.dynamic.locator(".chart-legend [data-period-role]").evaluate_all(
                'marks=>marks.slice(0,2).map(mark=>mark.style.getPropertyValue("--series"))'
            )[0],
            self.dynamic.locator(
                '.chart-legend [data-period-role="after"]'
            ).first.evaluate('mark=>mark.style.getPropertyValue("--series")'),
        )
        self.screenshot("dynamics.png")
        plot = self.dynamic.locator(".chart-plot-scroll")
        plot.scroll_into_view_if_needed()
        box = plot.bounding_box()
        self.page.mouse.move(
            box["x"] + box["width"] * 0.23, box["y"] + box["height"] * 0.25
        )
        tip = self.dynamic.locator(".chart-period-tooltip")
        expect(tip).to_contain_text("01.01.2024")
        expect(tip).to_contain_text("01.02.2024")
        expect(tip).to_contain_text("единицы исходного отчёта")
        self.page.mouse.move(5, 5)
        plot.focus()
        plot.press("Home")
        self.page.wait_for_function(
            "document.activeElement?.getAttribute('aria-label')?.includes('01.02.2024')"
        )
        self.page.keyboard.press("Escape")

        self.dynamic.get_by_role("button", name="Таблица точек").click()
        expect(self.dynamic.locator(".chart-plot-scroll")).to_be_hidden()
        row = (
            self.dynamic.get_by_role("row")
            .filter(has_text="День 3")
            .filter(has_text="Альфа")
        )
        expect(row).to_contain_text("03.01.2024")
        expect(row).to_contain_text("Нет отчёта")
        expect(row).to_contain_text("03.02.2024")
        with self.page.expect_download() as downloading:
            self.dynamic.get_by_role(
                "button", name="Скачать таблицу CSV: Динамика периодов"
            ).click()
        data = Path(downloading.value.path()).read_text(encoding="utf-8-sig")
        self.assertIn(
            '"День 3";"Альфа";"2024-01-03";"2024-01-03";"1";"";"Нет отчёта', data
        )
        self.assertIn('"Итого по выбранным работам";"390"', data)
        self.dynamic.get_by_role("button", name="Печать страницы").click()
        printed = self.page.evaluate("fixture.printed.at(-1)")
        self.assertTrue(any("День 3" in row and "Нет отчёта" in row for row in printed))
        self.dynamic.get_by_role("button", name="Печать итогов").click()
        self.assertTrue(
            any(
                "Итого по выбранным работам" in row
                for row in self.page.evaluate("fixture.printed.at(-1)")
            )
        )
        steps = self.panel.get_by_role("group", name="Шаг динамики")
        week = steps.get_by_role("button", name="Неделя")
        week.focus()
        self.page.keyboard.press("Space")
        expect(week).to_have_attribute("aria-pressed", "true")
        expect(steps.get_by_role("button", name="День")).to_have_attribute(
            "aria-pressed", "false"
        )
        expect(
            self.dynamic.get_by_role("row")
            .filter(has_text="Неделя 1")
            .filter(has_text="Альфа")
        ).to_contain_text("04.02.2024")
        steps.get_by_role("button", name="Месяц").click()
        expect(
            self.dynamic.get_by_role("row")
            .filter(has_text="Месяц 1")
            .filter(has_text="Альфа")
        ).to_contain_text("04.02.2024")

        organizations = self.panel.get_by_role(
            "group", name="Линии", exact=True
        ).get_by_role("button", name="Подразделения")
        organizations.click()
        self.panel.get_by_label("Состав показателя").select_option("selected")
        expect(self.dynamic.locator(".period-dynamics-totals")).to_contain_text("Север")
        self.assertTrue(
            self.page.evaluate(
                'fixture.calls.some(call=>call.command==="native_analysis_organization_trends"&&call.names?.includes("Альфа"))'
            )
        )
        for scale, width in [("80", 720), ("90", 920), ("standard", 1440)]:
            self.page.set_viewport_size({"width": width, "height": 1000})
            for theme, palette in [("light", "minimal"), ("dark", "industrial")]:
                self.page.locator("#refRoot").evaluate(
                    """(root,[scale,theme,palette])=>{
                    Object.assign(root.dataset,{uiSize:scale,theme,palette});
                    Object.assign(document.documentElement.dataset,{uiSize:scale,theme,palette});
                }""",
                    [scale, theme, palette],
                )
                expect(
                    self.dynamic.get_by_role("button", name="Линии", exact=True)
                ).to_be_visible()
                self.assertTrue(
                    self.page.evaluate(
                        "document.documentElement.scrollWidth<=document.documentElement.clientWidth+1"
                    )
                )
        self.totals.click()
        expect(self.dynamic).to_be_hidden()
        expect(self.panel.locator("#comparisonTable table").first).to_be_visible()
        self.view.click()
        expect(organizations).to_have_attribute("aria-pressed", "true")
        expect(steps.get_by_role("button", name="Месяц")).to_have_attribute(
            "aria-pressed", "true"
        )
        expect(self.panel.get_by_label("Состав показателя")).to_have_value("selected")

    def print_pdf(self, button, filename):
        self.dynamic.get_by_role("button", name=button, exact=True).click()
        destination = Path(os.environ.get("PERIOD_DYNAMICS_PDFS", self.output))
        destination.mkdir(parents=True, exist_ok=True)
        path = destination / filename
        self.page.pdf(path=str(path), prefer_css_page_size=True)

        # Some Windows builds default to Latin-1 regardless of Python's locale.
        def extract(mode):
            return subprocess.check_output(
                ["pdftotext", "-enc", "UTF-8", mode, str(path), "-"],
                text=True,
                encoding="utf-8",
            )

        layout = extract("-layout")
        bounds = extract("-bbox")
        pages = ElementTree.fromstring(bounds).findall(".//{*}page")
        self.assertTrue(pages)
        for page in pages:
            width, height = float(page.get("width")), float(page.get("height"))
            self.assertAlmostEqual(width, 595, delta=1)
            self.assertAlmostEqual(height, 842, delta=1)
            for word in page.findall("{*}word"):
                self.assertGreaterEqual(float(word.get("xMin")), 0, word.text)
                self.assertLessEqual(float(word.get("xMax")), width, word.text)
                self.assertGreaterEqual(float(word.get("yMin")), 0, word.text)
                self.assertLessEqual(float(word.get("yMax")), height, word.text)
        return layout, len(pages)

    @unittest.skipUnless(
        shutil.which("pdftotext"), "PDF text verification needs pdftotext"
    )
    def test_period_comparison_a4_keeps_dates_and_values_whole(self):
        self.page.evaluate("""async () => {
            fixture.printScenario = true;
            const [work, group] = fixture.names;
            work.name = 'Контрольная работа по обслуживанию внутриквартальных объектов';
            group.name = 'G';
            await referenceFilters.setOrganizations(['Север','Юг','Запад','Восток']);
            await referenceFilters.setWorks(false,[[group.key,group],[work.key,work]]);
        }""")
        common_period(self.page, "День", "2024-01-03", "2024-01-04", base="2024-01-01")
        self.view.click()
        self.panel.get_by_role("group", name="Показатель динамики").get_by_role(
            "button", name="Сумма / количество", exact=True
        ).click()
        expect(self.dynamic.locator(".period-dynamics-totals")).to_contain_text(
            "1 833,33"
        )
        self.dynamic.get_by_role("button", name="Таблица точек", exact=True).click()

        with self.subTest("totals"):
            layout, _ = self.print_pdf("Печать итогов", "work-totals.pdf")
            self.assertRegex(layout, r"1[ \u00a0]+833,33")
            self.assertRegex(layout, r"1[ \u00a0]+760,00")
            self.assertIn("обслуживанию", layout)
        with self.subTest("points"):
            layout, _ = self.print_pdf("Печать страницы", "work-points.pdf")
            for day in range(1, 5):
                # The page caption also contains dates. Require intact dates in the data cells.
                self.assertGreater(layout.count(f"0{day}.01.2024"), 2, layout)
            self.assertRegex(layout, r"2[ \u00a0]+333,33")
            self.assertRegex(layout, r"1[ \u00a0]+333,33")

        self.panel.get_by_role("group", name="Линии", exact=True).get_by_role(
            "button", name="Подразделения", exact=True
        ).click()
        self.panel.get_by_label("Состав показателя").select_option("selected")
        expect(
            self.dynamic.get_by_role("row")
            .filter(has_text="День 1")
            .filter(has_text="Юг")
        ).to_contain_text("Нет отчёта")
        with self.subTest("department points"):
            layout, _ = self.print_pdf("Печать страницы", "department-points.pdf")
            missing = re.search(
                r"^День 1\s+Юг\b[^\f]*?(?=^День|\f|\Z)", layout, re.MULTILINE
            )
            self.assertIsNotNone(missing, layout)
            self.assertIn("—", missing[0])
            self.assertIn("Нет", missing[0])
            self.assertIn("отчёта", missing[0])
            zero = re.search(r"^День 2\s+Юг\b[^\n]*", layout, re.MULTILINE)
            self.assertIsNotNone(zero, layout)
            self.assertEqual(len(re.findall(r"\b0,00\b", zero[0])), 2, zero[0])
        self.panel.get_by_role("group", name="Линии", exact=True).get_by_role(
            "button", name="Работы и группы", exact=True
        ).click()
        common_period(self.page, "День", "2024-01-15", "2024-01-28", base="2024-01-01")
        expect(
            self.dynamic.get_by_role("row")
            .filter(has_text="День 14")
            .filter(has_text="G (группа)")
        ).to_contain_text("28.01.2024")
        with self.subTest("multiple printed pages"):
            layout, pages = self.print_pdf("Печать страницы", "multipage-points.pdf")
            self.assertGreater(pages, 1)
            self.assertGreater(layout.count("28.01.2024"), 2, layout)
            self.assertEqual(
                pages,
                len(re.findall(r"^.*\bШаг\b.*\bОбъект\b.*$", layout, re.MULTILINE)),
            )

    def test_equal_values_keep_each_period_line_visible(self):
        self.page.evaluate("""async () => {
            const work=fixture.names[0];
            await referenceFilters.setOrganizations(['Север','Юг','Запад','Восток']);
            await referenceFilters.setWorks(false,new Map([[work.key,work]]));
        }""")
        self.view.click()
        self.panel.get_by_role("group", name="Линии", exact=True).get_by_role(
            "button", name="Подразделения"
        ).click()
        self.panel.get_by_label("Состав показателя").select_option("selected")
        self.panel.get_by_role("group", name="Показатель динамики").get_by_role(
            "button", name="Количество", exact=True
        ).click()
        paths = self.dynamic.locator("svg .chart-series")
        expect(paths).to_have_count(8)
        self.screenshot("coincident-lines.png")
        positions = paths.evaluate_all(
            "paths=>paths.map(path=>path.getPointAtLength(0).y)"
        )
        self.assertEqual(len(set(positions)), 8)
        expect(self.dynamic).to_contain_text("Совпадающие линии разнесены")
        plot = self.dynamic.locator(".chart-plot-scroll")
        plot.focus()
        plot.press("Home")
        tooltip = self.dynamic.locator(".chart-period-tooltip")
        expect(tooltip).to_be_visible()
        values = tooltip.locator("div > b").all_text_contents()
        self.assertEqual(len(values), 8)
        self.assertTrue(all(" · 2 · " in value for value in values), values)

    def test_long_range_keeps_work_pairs_and_only_shows_point_pager_for_the_table(self):
        self.view.click()
        self.page.evaluate("""() => {
            fixture.names.push({key:'work:d',name:'Дельта',kind:'work'});
            unifiedUI.publishScope(fixture.scope(unifiedUI.revision,'2024-01-01','2024-12-31'));
        }""")
        series_pager = self.dynamic.get_by_role("navigation", name="Серии графика")
        expect(series_pager).to_contain_text("1–8 из 10")
        series_pager.get_by_role("button", name="Следующая страница").click()
        legend = self.dynamic.locator(".chart-legend [data-period-role]")
        expect(legend).to_have_count(2)
        for role in ["Базовый", "Анализируемый"]:
            expect(legend.filter(has_text=role)).to_contain_text("Дельта")
        plot = self.dynamic.locator(".chart-plot-scroll")
        plot.focus()
        plot.press("End")
        tip = self.dynamic.locator(".chart-period-tooltip")
        for text in ["День 366", "31.12.2024", "Вне интервала"]:
            expect(tip).to_contain_text(text)
        self.page.keyboard.press("Escape")
        pager = self.dynamic.get_by_role(
            "navigation", name="Точки динамики периодов", include_hidden=True
        )
        expect(pager).to_have_count(1)
        expect(pager).to_be_hidden()
        self.dynamic.get_by_role("button", name="Таблица точек").click()
        expect(pager).to_contain_text("1–50")
        pager.get_by_role("button", name="Следующая страница").click()
        expect(pager).to_contain_text("51–100")
        expect(
            self.dynamic.get_by_role("row")
            .filter(has_text="День 11")
            .filter(has_text="Альфа")
        ).to_be_visible()
        self.dynamic.get_by_role("button", name="Линии", exact=True).click()
        expect(pager).to_be_hidden()
        self.dynamic.get_by_role("button", name="Таблица точек").click()
        expect(pager).to_contain_text("51–100")

    def test_comparison_only_uses_the_applied_common_baseline(self):
        self.view.click()
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            8
        )
        fold = common_filters(self.page)
        select_filter_period(fold, "Неделя", "range")
        self.assertTrue(fold.locator("[data-apply-filters]").is_enabled())
        expect(self.dynamic).to_contain_text("01.02.2024 — 04.02.2024")
        self.assertEqual(self.page.evaluate("unifiedUI.scope.displayType"), "day")
        fold.locator(":scope > summary").click()
        common_period(
            self.page, "День", "2024-02-01", "2024-02-04",
            base="2024-01-02", base_end="2024-01-04",
        )
        expect(self.panel.locator(".detail-date-scope")).to_contain_text("База 02.01.2024 — 04.01.2024")
        expect(self.dynamic).to_contain_text("02.01.2024 — 04.01.2024")
        expect(self.dynamic).to_contain_text("Интервалы разной длины")
        self.dynamic.get_by_role("button", name="Таблица точек").click()
        row = (
            self.dynamic.get_by_role("row")
            .filter(has_text="День 4")
            .filter(has_text="Альфа")
        )
        expect(row).to_contain_text("Вне интервала")
        expect(row).to_contain_text("04.02.2024")
        common_period(self.page, "День", "2024-02-01", "2024-02-04", base="2024-01-01")
        expect(self.panel.locator(".detail-date-scope")).to_contain_text("База 01.01.2024 — 04.01.2024")
        expect(self.dynamic).to_contain_text("01.01.2024 — 04.01.2024")
        expect(row).not_to_contain_text("Вне интервала")

    def test_superseded_reads_and_one_side_failure_clear_results(self):
        self.view.click()
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            8
        )
        self.page.evaluate("""() => {
            fixture.delays.push('2024-02-05');
            unifiedUI.publishScope(fixture.scope(7,'2024-02-05','2024-02-06'));
        }""")
        self.page.wait_for_function(
            "fixture.holds.some(read=>read.from==='2024-02-05')"
        )
        retained = self.dynamic.locator(".period-dynamics-totals")
        expect(retained.locator("table").first).to_be_visible()
        self.assertTrue(retained.evaluate("node => Boolean(node.closest('[inert]'))"))
        expect(self.page.locator("#comparisonUpdateStatus")).to_have_text(
            "Обновление сравнения…"
        )
        self.page.evaluate(
            "unifiedUI.publishScope(fixture.scope(7,'2024-02-07','2024-02-08',fixture.names.slice(0,1)))"
        )
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            2
        )
        expect(self.dynamic).to_contain_text("07.02.2024 — 08.02.2024")
        self.page.evaluate("fixture.holds.forEach(read=>read.resolve())")
        self.page.wait_for_function(
            "fixture.cancellations.includes('fixture-cancel-2024-02-05')"
        )
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            2
        )
        expect(self.dynamic).to_contain_text("07.02.2024 — 08.02.2024")

        self.page.evaluate("""() => {
            fixture.fail='2024-02-07';
            unifiedUI.publishScope(fixture.scope(7,'2024-02-07','2024-02-08',fixture.names.slice(0,1)));
        }""")
        expect(self.dynamic.get_by_role("status")).to_contain_text(
            "Источник временно недоступен"
        )
        expect(self.dynamic.locator(".period-dynamics-guide")).to_be_hidden()
        expect(self.dynamic.get_by_role("button", name="Печать итогов")).to_be_hidden()
        self.page.evaluate("fixture.fail=null")
        self.dynamic.get_by_role("button", name="Повторить загрузку").click()
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            2
        )

        self.page.evaluate("""async () => {
            fixture.delays.push('2024-02-09');
            unifiedUI.publishScope(fixture.scope(7,'2024-02-09','2024-02-10',fixture.names.slice(0,1)));
        }""")
        self.page.wait_for_function(
            "fixture.holds.some(read=>read.from==='2024-02-09')"
        )
        self.page.evaluate("""async () => {
            fixture.revision=8;
            await unifiedUI.refreshWorkspace();
            unifiedUI.publishScope(fixture.scope(8,'2024-02-11','2024-02-12',fixture.names.slice(0,1)));
        }""")
        expect(self.dynamic).to_contain_text("11.02.2024 — 12.02.2024")
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            2
        )
        self.page.evaluate("fixture.holds.forEach(read=>read.resolve())")
        expect(self.dynamic).to_contain_text("11.02.2024 — 12.02.2024")

        self.page.evaluate("""() => {
            fixture.delays.push('2024-02-13');
            unifiedUI.publishScope(fixture.scope(8,'2024-02-13','2024-02-14',fixture.names.slice(0,1)));
        }""")
        self.page.wait_for_function(
            "fixture.holds.some(read=>read.from==='2024-02-13')"
        )
        self.page.evaluate("""() => {
            fixture.workspace='fixture-2';
            document.querySelector('#sharedWorkspaceRetry').click();
        }""")
        self.page.wait_for_function(
            "sharedWorkspace.state.workspace_token==='fixture-2' && !sharedWorkspace.busy"
        )
        # Changing workspace clears the report and closes the comparison panel.
        expect(self.panel).to_be_hidden()
        self.page.wait_for_function(
            "fixture.cancellations.includes('fixture-cancel-2024-02-13')"
        )
        self.assertFalse(
            self.page.evaluate("""fixture.calls.some(call=>call.workspace==='fixture-2'&&
            call.command==='native_analysis_work_timelines')""")
        )
        select_standard_report(self.page)
        self.page.evaluate(
            "unifiedUI.publishScope(fixture.scope(8,'2024-02-15','2024-02-16',fixture.names.slice(0,1)))"
        )
        self.page.evaluate("referenceDesktop.openPanel('comparison')")
        expect(self.dynamic).to_be_visible()
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            2
        )
        expect(self.dynamic).to_contain_text("15.02.2024 — 16.02.2024")
        self.page.evaluate("fixture.holds.forEach(read=>read.resolve())")
        expect(self.dynamic.locator(".chart-legend [data-period-role]")).to_have_count(
            2
        )
        expect(self.dynamic).to_contain_text("15.02.2024 — 16.02.2024")
        self.assertTrue(
            self.page.evaluate("""fixture.calls.some(call=>call.from==='2024-02-15'&&
            call.command==='native_analysis_work_timelines'&&call.workspace==='fixture-2')""")
        )

    def test_analytics_text_fits_its_controls(self):
        from reference_analytics_text import check_analytics_text

        common_period(
            self.page, "День", "2024-02-01", "2024-02-04",
            base="2024-01-01", base_end="2024-01-02",
        )
        self.view.click()
        self.panel.get_by_role("group", name="Показатель динамики").get_by_role(
            "button", name="Сумма / количество", exact=True
        ).click()
        check_analytics_text(self.page, self.output)
