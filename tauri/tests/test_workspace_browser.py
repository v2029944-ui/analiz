"""Exercise the shipped desktop bundle with the standard local SQL transport fixture."""

import os
import re
import unittest
from itertools import pairwise
from unittest.mock import patch

import test_period_dynamics_browser as browser
from playwright.sync_api import expect


def calendar_colors(dialog, selected):
    """Compare effective sRGB colours, including transparent button surfaces."""
    return dialog.evaluate("""(dialog,pressed)=>{
      const ctx=document.createElement('canvas').getContext('2d',{willReadFrequently:true});
      function rgb(layers){
        ctx.clearRect(0,0,1,1);
        for(const color of layers){ctx.fillStyle=color;ctx.fillRect(0,0,1,1);}
        const [r,g,b,a]=ctx.getImageData(0,0,1,1).data;
        if(a!==255)throw Error('Unresolved calendar background');
        return [r,g,b];
      }
      function lum(values){
        const [r,g,b]=values.map(n=>n/255).map(c=>c<=.04045?c/12.92:((c+.055)/1.055)**2.4);
        return .2126*r+.7152*g+.0722*b;
      }
      function ratio(a,b){
        const x=lum(a)+.05,y=lum(b)+.05;
        return Math.max(x/y,y/x);
      }
      function read(selector){
        const cell=dialog.querySelector('.cal-grid button'+selector+':enabled[aria-pressed='+pressed+']');
        const layers=[];
        for(let n=cell;n;n=n.parentElement)layers.unshift(getComputedStyle(n).backgroundColor);
        const style=getComputedStyle(cell),text=rgb([style.color]),bg=rgb(layers);
        if(style.opacity!=='1')throw Error('Disabled styling on selectable dates');
        return {text,bg,contrast:ratio(text,bg)};
      }
      const main=read(':not(.adjacent)'),other=read('.adjacent');
      return {main,other,text:ratio(main.text,other.text),background:ratio(main.bg,other.bg)};
    }""", selected)


class WorkspaceContract(unittest.TestCase):
    setUpClass = classmethod(browser.PeriodDynamics.setUpClass.__func__)
    serve = browser.PeriodDynamics.serve

    def test_built_document_provides_workspace_hosts_before_any_script(self):
        page = self.browser.new_page(java_script_enabled=False)
        self.addCleanup(page.close)
        page.route("https://desktop.local.test/**", self.serve)
        page.goto("https://desktop.local.test/")
        sources = "\n".join(
            path.read_text(encoding="utf-8")
            for path in (browser.ROOT / "tauri/workspace").glob("*.tsx")
        )
        ids = set(
            re.findall(r"""(?:host|getElementById)\(\s*['"]([\w-]+)['"]""", sources)
        )
        ids.update(
            (
                "s1",
                "toolsPage",
                "sharedHeader",
                "desktopNavigation",
                "railAnalytics",
                "railManagement",
                "analyticsTabs",
                "managementTabs",
                "navigationPlace",
                "refSettings",
                "styleChoices",
                "appearancePreset",
                "divisionChart",
            )
        )
        selectors = {
            "#reportShell .filter-fold > summary": 1,
            "#s1 .metric-card": 3,
            "#s1 [data-print-report]": 1,
            "#s1 .data-card .card-heading button": 1,
            "#sharedHeader .head-tools": 1,
            "#toolsPage > header": 1,
            '#desktopNavigation [aria-current="page"]': 1,
            "#managementTabs button#refSettings": 1,
            "input#appearancePreset": 1,
        }
        for selector in re.findall(
            r"""document\.querySelector(?:All)?(?:<[^>]+>)?\(\s*['"]([^'"]+)['"]""",
            sources,
        ):
            selectors.setdefault(selector, 1)
        for key in sorted(ids):
            selectors["#" + key] = 1
        for selector, count in selectors.items():
            with self.subTest(selector=selector):
                self.assertEqual(page.locator(selector).count(), count, selector)


class Workspace(unittest.TestCase):
    setUpClass = classmethod(browser.PeriodDynamics.setUpClass.__func__)
    serve = browser.PeriodDynamics.serve

    def setUp(self):
        self.page = self.browser.new_page(viewport={"width": 1440, "height": 950})
        self.addCleanup(self.page.close)
        self.errors = []
        self.page.on("pageerror", lambda error: self.errors.append(str(error)))
        self.page.route("https://desktop.local.test/**", self.serve)
        self.page.add_init_script(
            path=str(browser.ROOT / "tests/fixtures/calendar-transport.js")
        )
        self.page.add_init_script(
            path=str(browser.ROOT / "tests/fixtures/period-dynamics-desktop.js")
        )

    def tearDown(self):
        self.assertEqual(self.errors, [])

    def open(self):
        self.page.goto("https://desktop.local.test/")
        browser.select_standard_report(self.page)

    def before_start(self, script, target="tauri-unified-app.js"):
        def inject(route):
            entry = (self.output / target).read_text(encoding="utf-8")
            route.fulfill(content_type="text/javascript", body=script + "\n" + entry)

        self.page.route("**/" + target, inject)

    def test_personal_report_detail_keeps_its_rows_while_paging(self):
        page = self.page
        self.before_start("""{
          const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
          const scope='e'.repeat(64),stamp={database:'A',epoch:1,revision:1,head:'first'};
          const divisions=['Север','Юг','Запад','Восток'].map((name,id)=>({id,name}));
          const view={id:'b'.repeat(32),name:'Объём работ',versions:[{
            fields:['Сумма','Объём'].map(name=>({name,digits:2,unit:''})),
            result:'Доля',unit:'%',digits:0,formula:{op:'ratio',numerator:0,denominator:1,factor:'100'}
          }]};
          const period={first:'2024-02-01',last:'2024-02-01'};
          __TAURI__.core.invoke=async (cmd,args)=>{
            if(cmd==='shared_workspace_status')return {...await invoke(cmd,args),parts_only:true};
            if(cmd!=='native_managed_report')return invoke(cmd,args);
            if(args.request.kind==='catalog'){
              const presets=managedPresets.open(scope,()=>true);
              if(!presets.items.length)await presets.save([{...managedPresets.blank(view),name:'Проверка',
                period:{kind:'fixed',...period},blocks:['detail']}]);
              return {kind:'catalog',scope,state:{stamp,registry:{views:[view],
                divisions,sources:[{id:1,name:'Пункт'}]}}};
            }
            const {offset,limit}=args.request.options.detail;
            if(offset&&window.failDetails)throw Error('Не удалось обновить строки');
            if(offset)await new Promise(done=>window.finishDetails=done);
            const metrics=rows=>({sums:[rows,2*rows],known:[rows,rows],rows,result:rows?50:null});
            const summary={period,documents:1,days:1,stamp,partial:[],excluded_versions:[],
              total:metrics(51),divisions:divisions.map(({id})=>({id,metrics:metrics(id?0:51)}))};
            const detail=Array.from({length:Math.min(limit,51-offset)},(_,i)=>({
              period,source:1,division:0,work:'Работа '+(offset+i+1),metrics:metrics(1)
            }));
            return {kind:'analyze',data:{summary,detail}};
          };
        }""", target="tauri-shared-workspace.js")
        page.goto("https://desktop.local.test/")
        view = page.locator("#managedViews [data-view-id]").first
        expect(page.locator("#managedViews")).to_contain_text("Проверка")
        if not view.is_visible():
            page.locator("#reportToggle").click()
        expect(view).to_be_visible()
        view.click()
        page.locator("#managedViews [data-managed-id]").click()
        rows = page.locator("#mdDetail tbody tr")
        expect(rows).to_have_count(50)
        next_page = page.locator("#mdDetailNext")
        next_page.click()
        page.wait_for_function("!!window.finishDetails", timeout=5000)
        try:
            self.assertEqual(rows.count(), 50)
            self.assertTrue(next_page.is_visible())
            self.assertTrue(next_page.evaluate("node=>!!node.closest('[inert]')"))
        finally:
            page.evaluate("finishDetails()")
        expect(rows).to_have_count(1)
        expect(rows).to_contain_text("Работа 51")
        expect(page.locator("#mdDetailHeading")).to_be_focused()
        page.locator("#mdDetailPrev").click()
        expect(rows).to_have_count(50)
        page.evaluate("window.failDetails=true")
        next_page.click()
        expect(page.locator("#mdOutput [role=alert]")).to_contain_text("Не удалось обновить строки")
        expect(rows).to_have_count(0)
        expect(page.locator("#mdCsv")).to_have_count(0)
        page.locator("#mdResetBlocks").click()
        expect(rows).to_have_count(50)
        expect(page.locator("#mdHeading")).to_be_focused()

    def test_report_picker_distinguishes_current_variant_and_commands(self):
        self.open()
        page = self.page
        toggle = page.locator("#reportToggle")
        selected = page.locator("#reportSelectedName")
        group = page.locator("#reportType")
        current = page.locator("#reportChoices [aria-current=true]")
        expect(selected).to_be_visible()
        expect(selected).to_have_text("Стандартная")
        toggle.press("Enter")
        expect(selected).to_be_hidden()
        expect(page.locator("#reportSelectedType")).to_be_hidden()
        expect(toggle).to_have_accessible_name("Отчёт · Выполненные работы · Стандартная")
        expect(current).to_have_count(1)
        expect(current).to_have_text("Стандартная")
        self.assertGreater(current.bounding_box()["x"], group.bounding_box()["x"])
        self.assertTrue(current.evaluate("""el => {
            const style = getComputedStyle(el);
            const divider = getComputedStyle(document.querySelector('#reportCreate'), '::before');
            return style.backgroundColor !== getComputedStyle(el.nextElementSibling).backgroundColor &&
                getComputedStyle(el, '::after').content !== 'none' &&
                parseFloat(divider.borderTopWidth) > 0;
        }"""))
        group.press("ArrowDown")
        expect(current).to_be_focused()
        page.keyboard.press("End")
        expect(page.locator("#reportCustomize")).to_be_focused()
        page.keyboard.press("Escape")
        expect(toggle).to_be_focused()
        expect(selected).to_be_visible()

    def test_report_flyout_uses_the_neon_rail_surface(self):
        self.open()
        page = self.page
        page.set_viewport_size({"width": 1280, "height": 680})
        page.evaluate("""() => {
            for (const node of [document.documentElement, refRoot])
                Object.assign(node.dataset, {theme:'light', palette:'neon', design:'neon'});
        }""")
        page.locator("#reportToggle").click()
        flyout = page.locator("#reportChoices:popover-open")
        expect(flyout).to_be_visible()
        self.assertTrue(flyout.evaluate("""el => {
            const rail = getComputedStyle(document.querySelector('#desktopNavigation'));
            const sample = document.createElement('span');
            sample.style.backgroundColor = 'var(--surface)';
            el.append(sample);
            const matches = getComputedStyle(sample).backgroundColor === rail.backgroundColor;
            sample.remove();
            return matches;
        }"""))
        page.locator('[data-preset-id="chart"]').click()
        expect(page.locator("#reportSelectedName")).to_have_text("Сначала график")

    def test_report_choice_ignores_late_success_and_error(self):
        page = self.page
        self.before_start("""{
          const invoke = __TAURI__.core.invoke;
          window.pickerProbe = {reads:0, hold:null, finish:null};
          __TAURI__.core.invoke = async (name,args) => {
            const probe = window.pickerProbe;
            if (name !== 'native_analysis_compare') return invoke(name,args);
            probe.reads++;
            const held = probe.hold;
            probe.hold = null;
            const result = await invoke(name,args);
            if (held) {
              await new Promise(resolve => {probe.finish=resolve;});
              if (held === 'error') throw Error('Запоздалый ответ');
              if (held === 'abort') throw new DOMException('Отменено','AbortError');
              result.summary.after.available_total.amount = 9876543;
            }
            return result;
          };
        }""", target="tauri-shared-workspace.js")
        page.goto("https://desktop.local.test/")
        self.assertTrue(page.evaluate("window.appReady"))
        trigger = page.locator("#reportToggle")
        group = page.locator("#reportType")
        expect(page.locator("#reportWelcome")).to_be_visible()
        group.press("Space")
        expect(page.locator("#reportPresets")).to_be_hidden()
        group.press("Enter")
        page.keyboard.press("Tab")
        page.keyboard.press("Escape")
        expect(trigger).to_be_focused()
        expect(trigger).to_have_attribute("aria-expanded", "false")
        self.assertEqual(page.evaluate("pickerProbe.reads"), 0)
        for kind in ("success", "error", "abort"):
            with self.subTest(kind=kind):
                page.evaluate("kind=>{pickerProbe.hold=kind;pickerProbe.finish=null}", kind)
                trigger.press("Enter")
                page.locator('[data-preset-id="standard"]').press("Space")
                page.wait_for_function("pickerProbe.finish !== null")
                trigger.press("Space")
                page.locator('[data-preset-id="chart"]').press("Enter")
                expect(page.locator("#s1")).to_have_attribute("aria-busy", "false")
                expect(page.locator("#s1 h1")).to_be_focused()
                total = page.locator("#s1 table tfoot")
                expect(total).to_contain_text("Итого")
                current = total.inner_text()
                page.evaluate("""async () => {
                  pickerProbe.finish();
                  await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
                }""")
                self.assertEqual(total.inner_text(), current)
                expect(page.locator("#reportSelectedName")).to_have_text("Сначала график")
                expect(page.locator("#s1 h1")).to_be_focused()
                expect(page.locator("#s1")).to_have_attribute("aria-busy", "false")
                expect(page.locator("body")).not_to_contain_text("Запоздалый ответ")

    def test_report_draft_isolation_and_conflict_on_first_save(self):
        self.open()
        page = self.page
        page.locator("#reportToggle").click()
        page.locator("#reportCreate").click()
        name = page.locator("#editName")
        name.fill("Личная сверка")
        page.locator('[data-block="chart"] [data-action="up"]').click()
        page.evaluate("unifiedUI.refreshWorkspace()")
        expect(name).to_be_visible()
        expect(name).to_have_value("Личная сверка")
        expect(page.locator("#editBlocks > div").first).to_have_attribute("data-block", "chart")
        # A second editor opened the same scope and saved before this one.
        page.evaluate("""async () => {
          const book=await reportPresets.open(unifiedUI.snapshot.preset_scope);
          const items=book.items;
          items.push({...reportPresets.standard(),id:crypto.randomUUID(),name:'Второе окно'});
          await book.save(items);
        }""")
        page.locator("#editSave").click()
        expect(page.locator("#editError")).to_contain_text("другом окне")
        page.locator("#editReload").click()
        expect(page.locator("#editError")).to_be_hidden()
        expect(name).to_have_value("Личная сверка")
        page.locator("#editSave").click()
        expect(page.locator("#reportSelectedName")).to_have_text("Личная сверка")
        self.open()
        page.locator("#reportToggle").click()
        expect(page.locator("[data-preset-id]")).to_have_text([
            "Стандартная", "Сначала график", "Второе окно", "Личная сверка"
        ])

    def test_report_exit_save_keeps_active_revision_and_block_visibility(self):
        self.open()
        page = self.page
        page.locator("#reportEdit").click()
        page.locator("#editName").fill("Оперативная")
        page.locator('[data-block="changes"] input').first.uncheck()
        page.locator("#editCancel").click()
        expect(page.locator("#discardStay")).to_be_focused()
        page.keyboard.press("Escape")
        expect(page.locator("#editName")).to_have_value("Оперативная")
        page.locator("#editCancel").click()
        page.locator("#discardSave").click()
        expect(page.locator("#reportSelectedName")).to_have_text("Оперативная")
        expect(page.locator("#s1 .insight-card")).to_be_hidden()
        page.locator("#summaryOrder").click()
        page.wait_for_function("reportPicker.active.rev===3")
        self.open()
        expect(page.locator("#summaryResults > #divisionChart:first-child")).to_be_visible()
        expect(page.locator("#s1 .insight-card")).to_be_hidden()
        page.locator("#reportEdit").click()
        page.locator("#editCopy").click()
        page.locator("#editName").fill("Отдельный вариант")
        page.locator("#editPosition").select_option(index=0)
        page.locator("#editChartMetric").select_option("count")
        page.locator('[data-block="table"] input').first.uncheck()
        page.locator("#editMetrics").uncheck()
        page.locator("#editSave").click()
        expect(page.locator('[data-chart-metric="count"]')).to_be_visible()
        expect(page.locator("#s1 .data-card")).to_be_hidden()
        page.locator("#reportEdit").click()
        page.locator("#editArchive").click()
        expect(page.locator("#reportWelcome")).to_be_visible()
        page.locator("[data-restore-id]").click()
        expect(page.locator("[data-preset-id]").first).to_have_text("Отдельный вариант")
        expect(page.locator("#reportWelcome")).to_be_visible()
        self.open()
        expect(page.locator("#reportSelectedName")).to_have_text("Оперативная")
        expect(page.locator("#s1 .data-card")).to_be_visible()

    def test_diagnostics_are_local_bounded_and_do_not_include_report_data(self):
        self.open()
        page = self.page
        expect(page.locator(".division-plot")).to_be_visible()
        screen = page.locator("#refRoot section.screen:visible").get_attribute("id")
        panel = page.locator("#refNative").get_attribute("data-panel")
        self.assertEqual(screen, "s1")
        self.assertTrue(panel)
        expected_route = f"{screen}/{panel}"
        self.assertTrue(
            page.evaluate("typeof analizWorkspace.diagnostics === 'function'")
        )
        page.evaluate("""async () => {
            for (let i = 0; i < 53; i++) {
                let attempted = false;
                analizWorkspace.showChart({
                    metric: 'amount',
                    result: {get organization_ranges() {
                        attempted = true;
                        throw new TypeError('private-report-value-' + i);
                    }},
                });
                while (!attempted) await new Promise(requestAnimationFrame);
            }
        }""")
        expect(page.locator("#divisionChart [role=status]")).to_be_visible()
        rows = page.evaluate("analizWorkspace.diagnostics()")
        self.assertEqual(len(rows), 50)
        self.assertNotIn("private-report-value", str(rows))
        self.assertNotIn("https://", str(rows))
        self.assertTrue(
            all(r["kind"] == "caught" and r["label"] == "диаграмма" for r in rows)
        )
        for row in rows:
            self.assertEqual(row["message"], "TypeError")
            self.assertEqual(row["route"], expected_route)
        self.assertTrue(all(r["time"] and r["componentStack"] for r in rows))
        self.assertTrue(
            page.evaluate("""() => {
            const snapshot = analizWorkspace.diagnostics();
            return Object.isFrozen(snapshot) && snapshot.every(Object.isFrozen);
        }""")
        )
        page.locator('[data-page="s2"]').click()
        page.locator('[data-page="s1"]').click()
        expect(page.locator(".division-plot")).to_be_visible()

    def test_detached_portal_target_does_not_break_navigation(self):
        self.open()
        page = self.page
        expect(page.locator("#s1 [data-print-report] svg")).to_have_count(1)
        page.evaluate("document.querySelector('#s1 [data-print-report]').remove()")
        page.locator('[data-page="s2"]').click()
        expect(page.locator("#s2")).to_be_visible()
        page.locator('[data-page="s1"]').click()
        expect(page.locator("#divisionChart .division-plot")).to_be_visible()
        expect(page.locator("#refSettings svg")).to_be_visible()
        self.assertTrue(
            page.evaluate("""() => analizWorkspace.diagnostics?.().some(
            e => e.kind === 'host' && e.message === 'print'
        ) === true""")
        )

    def test_portals_are_resolved_once_and_repeated_mount_preserves_roots(self):
        self.before_start("""{
            const api = window.analizWorkspace;
            window.analizWorkspace = {...api, mount(...args) {
                const first = api.mount(...args);
                window.sameView = () => api.mount(...args) === first;
                return first;
            }};
            const select = document.querySelector.bind(document);
            window.calendarLookups = 0;
            document.querySelector = selector => {
                if (selector === '#reportShell .filter-fold > summary') window.calendarLookups++;
                return select(selector);
            };
        }""")
        self.open()
        page = self.page
        expect(page.locator(".division-plot")).to_be_visible()
        page.evaluate("window.firstToggle = document.querySelector('.workspace-icon')")
        page.locator('[data-page="s2"]').click()
        page.locator('[data-page="s1"]').click()
        expect(page.locator(".division-plot")).to_be_visible()
        self.assertEqual(page.evaluate("calendarLookups"), 1)
        self.assertTrue(page.evaluate("sameView()"))
        self.assertTrue(
            page.evaluate("firstToggle === document.querySelector('.workspace-icon')")
        )
        expect(page.locator("#refSettings svg")).to_have_count(1)
        expect(page.locator(".division-plot")).to_be_visible()

    def test_summary_card_identity_survives_reordering(self):
        self.open()
        page = self.page
        cards = page.locator("#s1 .metric-card")

        def read_cards():
            expect(page.locator(".division-plot")).to_be_visible()
            return cards.evaluate_all("""nodes => nodes.map(card => [
                card.querySelector('.metric-name').textContent,
                card.querySelector('.metric-value').textContent,
                card.querySelector('.metric-symbol path').getAttribute('d'),
                getComputedStyle(card.querySelector('.metric-symbol')).color,
            ])""")

        original = read_cards()
        self.before_start("""{
            const grid = document.querySelector('#s1 .metrics-grid');
            grid.prepend(grid.querySelectorAll('.metric-card')[2]);
        }""")
        self.open()
        self.assertEqual(read_cards(), original[2:] + original[:2])

    def test_summary_actions_align_without_overlap(self):
        self.open()
        page = self.page
        page.evaluate("document.fonts.ready")
        for width in (720, 920, 921, 1320):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 900})
                actions = page.locator("#s1 .title-row button:visible")
                expect(actions).to_have_count(3)
                boxes = actions.evaluate_all("""buttons => buttons.map(button => {
                    const {left, right, top, height} = button.getBoundingClientRect();
                    const name = button.hasAttribute('data-print-report') ? 'print' : button.id;
                    const center = document.elementFromPoint((left + right) / 2, top + height / 2);
                    return {name, left, right, top, height, reachable: button.contains(center)};
                }).sort((a, b) => a.left - b.left)""")
                expected = (
                    ["reportEdit", "print", "summaryFilters"]
                    if width <= 920
                    else ["reportEdit", "summaryOrder", "print"]
                )
                self.assertEqual([box["name"] for box in boxes], expected)
                self.assertTrue(all(box["reachable"] for box in boxes), boxes)
                self.assertGreaterEqual(boxes[0]["left"], 0)
                self.assertLessEqual(boxes[-1]["right"], width)
                for left, right in pairwise(boxes):
                    self.assertGreaterEqual(right["left"] - left["right"], 6)
                for key in ("top", "height"):
                    values = [box[key] for box in boxes]
                    self.assertAlmostEqual(min(values), max(values), delta=0.5)
                csv = page.locator("#s1 .data-card .card-heading button").bounding_box()
                option = page.locator("#s1 label:has(#summaryPairedCsv)").bounding_box()
                gap = option["x"] - csv["x"] - csv["width"]
                self.assertGreaterEqual(gap, 6)
                self.assertLessEqual(gap, 16)
                self.assertAlmostEqual(
                    option["y"] + option["height"] / 2,
                    csv["y"] + csv["height"] / 2,
                    delta=0.5,
                )

    def test_summary_table_first_and_reversible_order(self):
        page = self.page
        page.set_viewport_size({"width": 1320, "height": 900})
        self.open()
        page.evaluate("document.fonts.ready")
        rows = page.locator("#s1 .data-card :is(tbody,tfoot) tr")
        expect(rows).to_have_count(5)
        expect(rows.last).to_contain_text("Итого")
        self.assertTrue(rows.evaluate_all("""rows => rows.every(row =>
          [...row.cells].every(cell => {
            const r = cell.getBoundingClientRect();
            return r.width > 0 && r.height > 0 && r.left >= 0 && r.right <= innerWidth &&
              r.top >= 0 && r.bottom <= innerHeight &&
              cell.contains(document.elementFromPoint(r.x+r.width/2, r.y+r.height/2));
          }))"""))
        order = page.locator("#summaryOrder")
        table = page.locator("#summaryResults > .data-card:first-child")
        chart = page.locator("#summaryResults > #divisionChart:first-child")
        expect(table).to_be_visible()
        page.locator(".division-sort").first.click()
        sorted_rows = rows.all_inner_texts()
        count = page.locator(".plot-switch").get_by_role("button", name="Количество")
        count.click()
        order.press("Enter")
        expect(order).to_be_focused()
        expect(chart).to_be_visible()
        expect(count).to_have_attribute("aria-pressed", "true")
        self.assertEqual(rows.all_inner_texts(), sorted_rows)
        page.wait_for_function("""() => {
          const key = 'analiz.report.presets.v1.' + unifiedUI.snapshot.preset_scope;
          return JSON.parse(localStorage.getItem(key))?.items[0].blocks[0].id === 'chart';
        }""")
        self.assertIsNone(page.evaluate("localStorage.getItem('analiz.summary.order')"))
        self.open()
        expect(chart).to_be_visible()
        order.press("Space")
        expect(table).to_be_visible()
        # Reorder updates the DOM before the Web Lock commits the preset.
        # As for chart above, require persistence before navigating away.
        page.wait_for_function("""() => {
          const key = 'analiz.report.presets.v1.' + unifiedUI.snapshot.preset_scope;
          return JSON.parse(localStorage.getItem(key))?.items[0].blocks[0].id === 'table';
        }""")
        self.open()
        expect(table).to_be_visible()

    def test_summary_invalid_and_unavailable_preference(self):
        self.open()
        page = self.page
        page.evaluate("""() => {
          localStorage.removeItem('analiz.report.presets.v1.first');
          localStorage.setItem('analiz.summary.order', 'invalid');
        }""")
        self.open()
        table = page.locator("#summaryResults > .data-card:first-child")
        expect(table).to_be_visible()
        page.add_init_script("""{
          for (const method of ['getItem', 'setItem']) {
            const original = Storage.prototype[method];
            Storage.prototype[method] = function(key, ...rest) {
              if (key === 'analiz.summary.order' || key.startsWith('analiz.report.presets.'))
                throw new DOMException('Blocked', 'SecurityError');
              return original.call(this, key, ...rest);
            };
          }
        }""")
        self.open()
        expect(table).to_be_visible()
        page.locator("#summaryOrder").click()
        expect(page.locator("#summaryResults > #divisionChart:first-child")).to_be_visible()
        self.open()
        expect(table).to_be_visible()

    def test_large_summary_values(self):
        page = self.page
        page.add_init_script("""{
          const invoke = __TAURI__.core.invoke;
          __TAURI__.core.invoke = async (name, args) => {
            const result = await invoke(name, args);
            if (name === 'native_analysis_compare') {
              const first = result.organization_ranges.after[0];
              const amount = 1234567890123, count = amount + 2;
              first.available_total = {amount, count, average: amount / count};
              const division = result.divisions.find(d => d.organization === first.org);
              division.amount = {base: 16, current: amount, delta: amount - 16};
            }
            return result;
          };
        }""")
        page.set_viewport_size({"width": 720, "height": 530})
        self.open()
        table = page.locator("#s1 .data-card .table-viewport")
        row = table.locator("tbody tr").filter(has_text="1 234 567 890 123,00")
        expect(row).to_have_count(1)
        page.evaluate("document.fonts.ready")
        for width in (720, 736, 760, 480):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 530})
                values = row.locator("td:visible").all_inner_texts()
                self.assertEqual(
                    ["".join(v.split()) for v in values[1:]],
                    ["1234567890123,00", "1234567890125", "+1234567890107,00"],
                )
                self.assertTrue(row.evaluate("""tr => {
                  let end = -Infinity;
                  return [...tr.cells].filter(c => c.offsetWidth).every(c => {
                    const range = document.createRange();
                    range.selectNodeContents(c);
                    const text = range.getBoundingClientRect();
                    const cell = c.getBoundingClientRect();
                    const fits = text.width > 0 && text.left > end &&
                      text.left >= cell.left && text.right <= cell.right;
                    end = text.right;
                    return fits;
                  });
                }"""))
        headers = table.locator(".division-sort:visible")
        headers.first.focus()
        for _ in range(headers.count() - 1):
            page.keyboard.press("Tab")
        expect(headers.last).to_be_focused()
        expect(headers.last).to_be_in_viewport(ratio=1)
        self.assertTrue(table.evaluate("t => t.scrollLeft > 0"))

    def test_summary_partial_amount_and_compact_focus(self):
        page = self.page
        page.add_init_script("""{
          const invoke = __TAURI__.core.invoke;
          __TAURI__.core.invoke = async (name, args) => {
            const result = await invoke(name, args);
            if (name === 'native_analysis_compare') result.summary.after.amount_missing_rows = 1;
            return result;
          };
        }""")
        self.open()
        page.locator(".plot-switch button").first.focus()
        page.set_viewport_size({"width": 720, "height": 530})
        layout = page.locator("#summaryLayout")
        expect(page.locator("#s1 .data-card tbody tr:visible")).to_have_count(4)
        expect(page.locator("#s1 .data-card tfoot")).to_be_visible()
        expect(layout).to_be_focused()
        expect(layout).to_be_in_viewport(ratio=1)
        amount = page.locator('#s1 [data-metric="amount"]')
        expect(amount).to_contain_text("Сравниваются известные суммы")
        self.assertTrue(amount.evaluate("""card => {
          const bounds = selector => {
            const range = document.createRange();
            range.selectNodeContents(card.querySelector(selector));
            return range.getBoundingClientRect();
          };
          return bounds('.metric-name').right <= bounds('.metric-value').left;
        }"""))
        for key in ("Enter", "Space"):
            layout.press(key)
            expect(layout).to_be_focused()
            expect(layout).to_be_in_viewport(ratio=1)

    def test_plot_switch_leaves_table_metric_unchanged(self):
        self.open()
        page = self.page
        plot = page.locator("#divisionChart")
        expect(plot.locator(".division-plot")).to_be_visible()
        metric = page.evaluate("referenceFilters.scope.metric")
        self.assertIn(metric, ("amount", "count"))
        button = plot.get_by_role(
            "button", name="Количество" if metric == "amount" else "Сумма"
        )
        button.click()
        expect(button).to_have_attribute("aria-pressed", "true")
        self.assertEqual(page.evaluate("referenceFilters.scope.metric"), metric)

    def test_confirmed_day_is_ready_to_apply_when_calendar_closes(self):
        self.open()
        page = self.page
        browser.common_period(page, "День", "2024-02-01")
        page.wait_for_function("referenceFilters.scope?.displayFrom === '2024-02-01'")
        filters = browser.common_filters(page)
        apply = filters.locator("[data-apply-filters]")
        page.evaluate("""() => {
            const calculate = calendarFixture.nativeFilterPeriods;
            calendarFixture.nativeFilterPeriods = async request => {
                if (request.current.from === '2024-02-02')
                    await new Promise(done => { window.releaseDay = done; });
                return calculate(request);
            };
        }""")
        filters.locator('[data-date="start"]').click()
        calendar = page.locator("dialog.period-calendar[open]")
        calendar.locator('[data-stamp="2024-02-02"]').click()
        calendar.get_by_role("button", name="Подтвердить", exact=True).click()
        page.wait_for_function("typeof window.releaseDay === 'function'")
        self.assertTrue(calendar.is_visible())
        self.assertFalse(apply.is_enabled())
        self.assertEqual(
            page.evaluate("referenceFilters.scope.displayFrom"), "2024-02-01"
        )
        page.evaluate("window.releaseDay()")
        expect(calendar).to_have_count(0)
        self.assertTrue(apply.is_enabled())
        browser.apply_filter_edits(page)
        page.wait_for_function("referenceFilters.scope?.displayFrom === '2024-02-02'")
        self.assertEqual(
            page.evaluate("referenceFilters.scope.displayTo"), "2024-02-02"
        )

    def test_update_badge_keeps_the_original_button_after_delayed_start_and_resize(
        self,
    ):
        self.before_start("""{
            window.originalSettings = document.getElementById('refSettings');
            const api = window.__TAURI__, invoke = api.core.invoke;
            api.core.invoke = async (cmd, args) => {
                if (cmd === 'shared_workspace_status')
                    await new Promise(resolve => setTimeout(resolve, 60));
                if (cmd === 'updater_configured') return true;
                return invoke(cmd, args);
            };
            api.updater = {check: async () => ({version: '2.0.1', currentVersion: '2.0.0'})};
        }""")
        self.open()
        page = self.page
        button = page.locator("#refSettings")
        badge = button.locator("#appUpdateBadge")
        expect(badge).to_be_visible()
        expect(button).to_have_attribute("aria-label", re.compile("обновление 2.0.1"))
        self.assertTrue(button.evaluate("node => node === window.originalSettings"))
        page.locator("#deferAppUpdate").click()
        for width in (720, 1440):
            page.set_viewport_size({"width": width, "height": 800})
            button.click()
            expect(badge).to_be_visible()
            expect(button).to_have_attribute(
                "aria-label", re.compile("обновление 2.0.1")
            )
            expect(page.locator("#appUpdateBadge")).to_have_count(1)

    def test_navigation_render_failure_keeps_static_controls_and_chart(self):
        self.before_start("""{
            const select = document.querySelector.bind(document);
            document.querySelector = selector => {
                if (selector === '#reportShell .filter-fold > summary')
                    throw Error('navigation render fault');
                return select(selector);
            };
        }""")
        self.open()
        page = self.page
        expect(page.locator("#refRoot")).to_have_attribute("data-basic-navigation", "")
        expect(page.locator("#divisionChart .division-plot")).to_be_visible()
        page.locator('[data-page="s2"]').click()
        expect(page.locator("#s2")).to_be_visible()
        page.locator('[data-page="s1"]').click()
        page.locator('[data-page="comparison"]').click()
        expect(page.locator("#comparison")).to_be_visible()
        page.set_viewport_size({"width": 720, "height": 750})
        page.locator("#refSettings").click()
        expect(page.locator("#storage")).to_be_visible()
        page.locator("#backBtn").click()
        expect(page.locator("#comparison")).to_be_visible()

    def test_navigation_recovers_on_next_route_after_temporary_render_failure(self):
        self.before_start("""{
            const select = document.querySelector.bind(document);
            window.failNavigation = true;
            window.settingsButton = document.getElementById('refSettings');
            document.querySelector = selector => {
                if (window.failNavigation && selector === '#reportShell .filter-fold > summary')
                    throw Error('temporary navigation fault');
                return select(selector);
            };
        }""")
        page = self.page
        errors = []
        page.on(
            "console",
            lambda msg: errors.append(msg.text) if msg.type == "error" else None,
        )
        self.open()
        settings = page.locator("#refSettings")
        expect(page.locator("#refRoot[data-basic-navigation]")).to_have_count(1)
        expect(settings.locator(".navigation-label")).to_have_count(1)
        self.assertTrue(any("навигация" in error for error in errors), errors)
        page.evaluate("window.failNavigation = false")
        page.locator('[data-page="s2"]').click()
        expect(page.locator("#s2")).to_be_visible()
        expect(settings.locator("svg")).to_be_visible()
        expect(page.locator("#refRoot[data-basic-navigation]")).to_have_count(0)
        expect(page.locator(".workspace-link .navigation-label")).to_have_count(0)
        self.assertTrue(settings.evaluate("node => node === window.settingsButton"))
        settings.click()
        expect(page.locator("#storage")).to_be_visible()
        expect(settings).to_have_attribute("aria-expanded", "true")

    def test_missing_decorative_anchor_keeps_full_navigation(self):
        self.before_start("""{
            const select = document.querySelector.bind(document);
            document.querySelector = selector =>
                selector === '#s1 [data-print-report]' ? null : select(selector);
        }""")
        self.open()
        expect(self.page.locator("#s1 [data-print-report] svg")).to_have_count(0)
        expect(self.page.locator("#refSettings svg")).to_be_visible()
        self.page.locator("#refSettings").click()
        expect(self.page.locator("#styleChoices [data-preset]")).to_have_count(6)

    def test_failed_chart_does_not_unmount_navigation_and_recovers(self):
        self.open()
        page = self.page
        chart = page.locator("#divisionChart")
        expect(chart.locator(".division-plot")).to_be_visible()
        page.evaluate("analizWorkspace.showChart({metric:'amount',result:null})")
        expect(chart.get_by_role("status")).to_contain_text("диаграмм")
        page.locator('[data-page="s2"]').click()
        expect(page.locator("#s2")).to_be_visible()
        page.locator('[data-page="s1"]').click()
        expect(chart.locator(".division-plot")).to_be_visible()

    def test_one_analytics_list_retains_active_section_and_scope_on_resize(self):
        self.open()
        page = self.page
        tabs = page.locator("#analyticsTabs")
        active = tabs.locator('[data-section="comparison"]')
        expect(page.locator("#railAnalytics #analyticsTabs")).to_be_visible()
        expect(page.locator("#toolsPage > header .tool-tabs:visible")).to_have_count(0)
        for key in (
            "chartPanel",
            "structurePanel",
            "usualPanel",
            "regularityPanel",
            "comparison",
        ):
            button = tabs.locator(f'[data-section="{key}"]')
            button.focus()
            page.keyboard.press("Enter")
            expect(page.locator("#refNative")).to_have_attribute("data-panel", key)
            expect(button).to_be_focused()
            expect(button).to_have_attribute("aria-current", "page")
            expect(page.locator("#toolsTitle")).to_be_in_viewport()
        scope = page.evaluate("JSON.stringify(referenceFilters.scope)")
        for width in (720, 1100, 1099, 1440):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 850})
                host = "#toolsPage" if width < 1100 else "#railAnalytics"
                expect(page.locator(f"{host} #analyticsTabs")).to_be_visible()
                expect(page.locator("#analyticsTabs button")).to_have_count(5)
                expect(
                    page.get_by_role("button", name="Динамика", exact=True)
                ).to_have_count(1)
                expect(active).to_have_attribute("aria-pressed", "true")
                expect(active).to_be_focused()
                expect(page.locator("#comparison")).to_be_visible()
                self.assertEqual(
                    scope, page.evaluate("JSON.stringify(referenceFilters.scope)")
                )
        for width in (320, 390, 680, 681, 690, 691, 720, 900, 901, 920, 921, 1100):
            page.set_viewport_size({"width": width, "height": 530})
            expect(tabs).to_be_visible()
            self.assertTrue(
                page.evaluate("""() => {
                const rect = selector => document.querySelector(selector).getBoundingClientRect();
                const nav = rect('#sharedHeader .main-nav'), tools = rect('#sharedHeader .head-tools');
                return nav.right <= tools.left + 1 || nav.top >= tools.bottom - 1;
            }"""),
                width,
            )
        page.set_viewport_size({"width": 1440, "height": 850})
        page.locator("#refSettings").click()
        page.locator("#appearanceFilterPlacement").check()
        page.locator("#backBtn").click()
        expect(page.locator("#toolsPage #analyticsTabs")).to_be_visible()
        expect(active).to_have_attribute("aria-pressed", "true")
        expect(page.locator("#comparison")).to_be_visible()
        tabs.locator('[data-section="chartPanel"]').click()
        expect(page.locator("#chartPanel")).to_be_visible()

    def test_one_settings_entry_follows_window_and_keeps_focus(self):
        self.open()
        page = self.page
        settings = page.locator("#refSettings")
        expect(settings).to_have_count(1)
        expect(page.locator("#railManagement #refSettings")).to_be_visible()
        page.get_by_role("button", name="Свернуть меню").click()
        expect(settings).to_be_visible()
        settings.focus()
        page.keyboard.press("Enter")
        expect(page.locator("#toolsTitle")).to_be_focused()
        expect(page.locator("#toolsPage > header .tool-tabs:visible")).to_have_count(0)
        expect(page.locator("#storage")).to_be_visible()
        expect(page.locator("#styleChoices [data-preset]")).to_have_count(6)
        expect(
            page.locator("select#appearancePreset, #appearancePresetHelp")
        ).to_have_count(0)
        expect(page.get_by_text("Готовый стиль", exact=True)).to_have_count(0)
        for width in (720, 920, 1099, 1100, 1440):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 730})
                host = "#toolsPage" if width < 1100 else "#railManagement"
                expect(page.locator(f"{host} #refSettings")).to_be_visible()
                expect(page.locator("#managementTabs button:visible")).to_have_count(4)
                expect(
                    page.get_by_role("button", name="Настройки", exact=True)
                ).to_have_count(1)
                self.assertTrue(
                    page.evaluate("document.documentElement.scrollWidth <= innerWidth")
                )
        page.locator("#backBtn").click()
        expect(settings).to_be_focused()
        page.set_viewport_size({"width": 720, "height": 530})
        expect(page.locator(".head-tools #refSettings")).to_be_visible()
        expect(page.locator("#managementTabs button:visible")).to_have_count(1)
        settings.click()
        expect(page.locator("#storage")).to_be_visible()
        page.keyboard.press("Escape")
        expect(page.locator("#storage")).to_be_hidden()
        expect(settings).to_be_focused()

    def test_folding_a_pending_period_keeps_scroll_and_right_inset(self):
        self.open()
        page = self.page
        page.set_viewport_size({"width": 1440, "height": 650})
        fold = page.locator("#reportShell .filter-fold")
        trigger = fold.locator(":scope > summary")
        trigger.click()
        period = fold.locator("[data-period-selection]")
        draft = "day:single" if period.input_value() != "day:single" else "week:range"
        period.select_option(draft)
        expect(fold.locator("[data-cancel-filters]")).to_be_visible()
        page.locator("#sharedHeader .main-nav button").first.focus()
        page.evaluate("scrollTo(0,560)")

        def position():
            return page.evaluate("""async () => {
              await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
              const box=document.querySelector('#reportShell .report-filter').getBoundingClientRect();
              return [scrollY,box.left,box.right];
            }""")

        start = position()
        self.assertGreater(start[0], 150)
        for key, opened in (("Enter", False), ("Enter", True), ("Escape", False)):
            trigger.press(key)
            expect(fold).to_have_js_property("open", opened)
            current = position()
            for value, old in zip(current, start):
                self.assertAlmostEqual(value, old, delta=2, msg=(key,start,current))
            if opened:
                expect(period).to_have_value(draft)

    def test_top_filters_fit_the_available_width_with_and_without_the_rail(self):
        self.open()
        page = self.page
        fold = page.locator("#reportShell .filter-fold")
        fold.locator("summary").click()
        for width in (720, 851, 920, 1099, 1100, 1151, 1320, 1440, 1600, 1920):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 730})
                expect(fold).to_be_visible()
                # Chromium's select can clip the selected label without reporting
                # scroll overflow. Measure its text and leave room for the arrow.
                bad = fold.evaluate("""root => {
                    const ctx = document.createElement('canvas').getContext('2d');
                    const clipped = [];
                    for (const field of root.querySelectorAll('select, .date-field-trigger, .filter-picker')) {
                        if (!field.offsetWidth) continue;
                        if (field.matches('select')) {
                            const style = getComputedStyle(field);
                            ctx.font = style.font;
                            const space = field.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
                            const label = field.selectedOptions[0].text;
                            if (ctx.measureText(label).width + 16 > space) clipped.push(label);
                        } else if (field.scrollWidth > field.clientWidth + 1 || field.scrollHeight > field.clientHeight + 1) {
                            clipped.push(field.innerText);
                        }
                    }
                    return clipped;
                }""")
                self.assertEqual(bad, [])
                self.assertTrue(
                    page.evaluate("document.documentElement.scrollWidth <= innerWidth")
                )

    def assert_calendar_colors(self, dialog, selected, context):
        values = calendar_colors(dialog, selected)
        detail = (context, selected, values)
        # Readability is measured against each cell's own surface. Separate
        # product thresholds compare month to month, not text against a fill.
        for key in ("main", "other"):
            self.assertGreaterEqual(values[key]["contrast"], 4.5, detail)
        self.assertGreaterEqual(values["text"], 2.0, detail)
        self.assertGreaterEqual(values["background"], 1.12, detail)
        if "dark" in context and not selected:
            # Adjacent dates form a lighter band on dark themes, never black tiles.
            self.assertGreater(sum(values["other"]["bg"]), sum(values["main"]["bg"]), detail)
        gray = values["other"]["text"]
        self.assertLessEqual(max(gray) - min(gray), 12, detail)

    def test_calendar_month_break_in_week_range_and_keyboard_selection(self):
        self.open()
        page = self.page
        page.emulate_media(reduced_motion="reduce")
        fold = page.locator("#reportShell .filter-fold")
        fold.locator("summary").click()
        trigger = fold.locator(".date-field-trigger").last
        dialog = page.locator(".period-calendar[open]")
        page.mouse.move(0, 0)
        for mode in ("week", "range", "day"):
            trigger.evaluate("""(anchor,mode)=>{
              window.calendarAction=null;
              const apply=(a,b)=>{window.calendarAction=[a,b]};
              referenceCalendar.open({title:'Период',anchor,initial:'2024-02-02',
                unit:mode==='week'?'week':'day',apply,
                range:mode==='range'?{from:'2024-01-31',to:'2024-02-04',apply}:null,
                allowed:{has:stamp=>stamp!=='2024-01-29'&&stamp!=='2024-02-15'}});
            }""", mode)
            outside = dialog.locator('[data-stamp="2024-01-31"]')
            blocked = dialog.locator('[data-stamp="2024-01-29"]')
            expect(blocked).to_be_disabled()
            expect(outside).to_be_enabled()
            expect(dialog.locator('[data-stamp="2024-02-29"]')).to_be_enabled()
            if mode != "day":
                expect(outside).to_have_attribute("aria-pressed", "true")
                for theme in ("light", "dark"):
                    for palette in ("minimal", "glass", "neon", "paper", "corporate", "industrial"):
                        page.evaluate("""([theme,palette])=>{
                            for(const root of [document.documentElement,refRoot])
                              Object.assign(root.dataset,{theme,palette,design:palette});
                        }""", [theme, palette])
                        self.assert_calendar_colors(dialog, True, (mode, theme, palette))
                        self.assertTrue(outside.evaluate("""el=>
                            parseFloat(getComputedStyle(el).borderTopWidth)>=2 &&
                            parseFloat(getComputedStyle(el).borderBottomWidth)>=2"""))
            outside.hover()
            self.assertTrue(outside.evaluate("e=>getComputedStyle(e).boxShadow!=='none'"))
            dialog.locator('[data-stamp="2024-02-01"]').focus()
            page.keyboard.press("ArrowLeft")
            expect(outside).to_be_focused()
            self.assertTrue(outside.evaluate("""e=>e.matches(':focus-visible') &&
                getComputedStyle(e).outlineStyle!=='none'"""))
            if mode == "range":
                page.emulate_media(forced_colors="active")
                self.assertTrue(outside.evaluate("""e=>getComputedStyle(e).textDecorationLine.includes('underline')
                     && getComputedStyle(e).outlineStyle!=='none'"""))
                page.emulate_media(forced_colors="none")
                page.keyboard.press("Escape")
                self.assertIsNone(page.evaluate("window.calendarAction"))
            else:
                if mode == "day":
                    outside.click()
                else:
                    page.keyboard.press("Space")
                expect(dialog.locator(".cal-toolbar")).to_contain_text("Январь")
                expect(outside).not_to_have_class(re.compile("adjacent"))
                dialog.locator(".cal-confirm").click()
                self.assertEqual(page.evaluate("window.calendarAction[0]"), "2024-01-31")
            expect(dialog).to_have_count(0)
            expect(trigger).to_be_focused()

    def test_organization_filter_shows_all_without_search_and_keeps_keyboard_draft(self):
        self.open()
        page = self.page
        fold = page.locator("#reportShell .filter-fold")
        fold.locator("summary").click()
        orgs = fold.locator('[data-pick="orgs"]')
        names = page.evaluate("unifiedUI.snapshot.org_names")
        self.assertEqual(len(names), 4)  # the synthetic fixture, no production limit
        original = page.evaluate("referenceFilters.scope.organizations")
        orgs.press("Enter")
        dialog = page.locator("#sheet")
        rows = dialog.get_by_role("checkbox")
        count = dialog.locator("output")
        expect(dialog.locator('input[type=search],.filter-search-label,.filter-clear-one')).to_have_count(0)
        expect(dialog.locator(".filter-checkboxes > label")).to_have_text(names)
        expect(rows.first).to_be_focused()
        page.keyboard.press("Space")
        expect(count).to_have_text("Выбрано 3 из 4")
        page.keyboard.press("Escape")
        expect(orgs).to_be_focused()
        orgs.press("Enter")
        expect(count).to_have_text("Выбрано 4 из 4")
        dialog.get_by_role("button", name="Снять выбор").press("Enter")
        expect(count).to_have_text("Выбрано 0 из 4")
        rows.first.press("Space")
        page.keyboard.press("Tab")
        expect(rows.nth(1)).to_be_focused()
        page.keyboard.press("Space")
        expect(count).to_have_text("Выбрано 2 из 4")
        dialog.get_by_role("button", name="Применить").press("Enter")
        expect(orgs).to_have_text("Выбрано 2 из 4")
        self.assertEqual(page.evaluate("referenceFilters.scope.organizations"), original)
        fold.locator("[data-apply-filters]").click()
        page.wait_for_function("referenceFilters.scope?.organizations.length===2")
        self.assertEqual(page.evaluate("referenceFilters.scope.organizations"), names[:2])
        if not fold.evaluate("e=>e.open"):
            fold.locator("summary").click()
        orgs.click()
        expect(rows).to_have_count(len(names))
        dialog.get_by_role("button", name="Выбрать все").click()
        expect(count).to_have_text("Выбрано 4 из 4")
        dialog.get_by_role("button", name="Применить").click()
        expect(orgs).to_have_text("Все (4)")
        fold.locator('[data-pick="works"]').click()
        expect(dialog.get_by_role("searchbox", name="Найти работу")).to_be_visible()
        page.keyboard.press("Escape")

    def test_calendar_adjacent_month_and_picker_palette(self):
        self.open()
        page = self.page
        page.emulate_media(reduced_motion="reduce")
        fold = page.locator("#reportShell .filter-fold")
        fold.locator("summary").click()
        trigger = fold.locator(".date-field-trigger").last
        for initial, next_month in (("2023-12-18", "2024-01"), ("2024-01-15", "2024-02")):
            trigger.evaluate("""(anchor,initial)=>referenceCalendar.open({
                title:'Период', anchor, initial, apply:()=>{throw Error('unexpected change')}
            })""", initial)
            dialog = page.locator(".period-calendar")
            for month in (initial[:7], next_month):
                if month == next_month:
                    dialog.get_by_role("button", name="Вперёд по календарю").click()
                self.assertTrue(dialog.evaluate("""(el,month)=>
                    [...el.querySelectorAll('[data-stamp]')].every(b=>
                      b.classList.contains('adjacent')===!b.dataset.stamp.startsWith(month))
                """, month))
                if month == "2024-02":
                    expect(dialog.locator('[data-stamp="2024-02-29"]')).to_be_enabled()
                other = dialog.locator(".adjacent[aria-pressed=false]").first
                expect(other).to_be_enabled()
                for theme in ("light", "dark"):
                    for palette in ("minimal", "glass", "neon", "paper", "corporate", "industrial"):
                        page.evaluate("""([theme,palette])=>{
                          for(const n of [document.documentElement,refRoot])
                            Object.assign(n.dataset,{theme,palette,design:palette});
                        }""", [theme, palette])
                        self.assert_calendar_colors(dialog, False, (month, theme, palette))
            dialog.get_by_role("button", name="Назад по календарю").click()
            self.assertTrue(dialog.evaluate("""(el,month)=>
                [...el.querySelectorAll('[data-stamp]')].every(b=>
                  b.classList.contains('adjacent')===!b.dataset.stamp.startsWith(month))
            """, initial[:7]))
            other.focus()
            page.keyboard.press("ArrowRight")
            expect(other).not_to_be_focused()
            page.keyboard.press("Escape")
            expect(dialog).to_have_count(0)
        for selector in ("[data-period-selection]", "[data-compare]"):
            field = fold.locator(selector)
            previous = field.input_value()
            field.click()
            if page.evaluate("CSS.supports('appearance','base-select')"):
                self.assertTrue(field.evaluate("""el=>{
                  const selected=el.selectedOptions[0],picker=getComputedStyle(el,'::picker(select)');
                  return el.matches(':open')&&picker.backgroundColor===getComputedStyle(el.querySelector('option:not(:checked)')).backgroundColor&&
                    getComputedStyle(selected,'::checkmark').color===getComputedStyle(selected).color;
                }"""))
            page.keyboard.press("Escape")
            expect(field).to_have_value(previous)

    def test_work_rows_hover_keyboard_and_nested_group_selection(self):
        self.open()
        page = self.page
        page.evaluate("""()=>{
          const invoke=__TAURI__.core.invoke;
          __TAURI__.core.invoke=async(cmd,args)=>{
            const data=await invoke(cmd,args);
            if(cmd==='unified_name_options'){
              const group=data.rows.find(row=>row.kind==='group');
              if(group)group.has_children=true;
            }
            return data;
          };
        }""")
        fold = page.locator("#reportShell .filter-fold")
        fold.locator("summary").click()
        fold.locator('[data-pick=works]').click()
        row = page.locator("#sheet .work-picker-row").first
        label = row.locator("label").first
        group = label.locator(".work-group-option")
        box = label.get_by_role("checkbox")
        expect(group).to_be_visible()
        from reference_organization_contrast import check_marks
        check_marks(page, label, self.output)
        expect(row.locator(".work-picker-toggle")).to_have_attribute("aria-expanded", "false")
        group.hover()
        self.assertTrue(group.evaluate("""el=>getComputedStyle(el).color===
            getComputedStyle(el,'::before').backgroundColor"""))
        selected = box.is_checked()
        group.click()
        expect(box).to_be_checked(checked=not selected)
        box.press("Space")
        expect(box).to_be_checked(checked=selected)
        expect(row.locator(".work-picker-toggle")).to_have_attribute("aria-expanded", "false")
        page.keyboard.press("Escape")
        expect(fold.locator('[data-pick=works]')).to_be_focused()
        page.emulate_media(forced_colors="active")
        fold.locator('[data-pick=works]').click()
        expect(box).to_be_visible()
        self.assertTrue(group.evaluate("""el=>{
          const icon=getComputedStyle(el,'::before');
          return icon.backgroundColor===getComputedStyle(el).color&&
            getComputedStyle(el.parentElement.querySelector('input')).appearance==='auto';
        }"""))
        page.keyboard.press("Escape")

    def test_local_operation_hints_finish_independently_and_do_not_duplicate_csv(self):
        self.open()
        page = self.page
        export = page.locator("#s1 .data-card button").first
        expect(export).to_be_enabled()
        page.evaluate("""()=>{
          const original=__TAURI__.core.invoke;
          window.operationsTest={exports:0};
          __TAURI__.dialog.save=async()=>'example.csv';
          __TAURI__.core.invoke=async(name,args)=>{
            if(name.endsWith('_csv')){
              operationsTest.exports++;
              return new Promise((resolve,reject)=>operationsTest.reject=reject);
            }
            return original(name,args);
          };
        }""")
        previous_title = export.get_attribute("title")
        export.click()
        export.dispatch_event("click")
        pos = export.bounding_box()
        expect(export).to_have_attribute("data-operation-hint", "Экспортируем CSV…")
        expect(page.locator("#s1 .data-card .operation-hint")).to_have_count(0)
        self.assertEqual(export.bounding_box(), pos)
        self.assertEqual(page.evaluate("operationsTest.exports"), 1)
        page.evaluate("s1.setAttribute('aria-busy','true')")
        calculation = page.locator("#appActivityText")
        expect(calculation).to_contain_text("Обновляем сводку")
        expect(calculation).to_contain_text("Экспортируем CSV")
        expect(page.locator(".operation-hint:has(+ #s1)")).to_have_count(0)
        page.evaluate("operationsTest.reject(Error('test error'))")
        expect(page.locator("#s1 button[data-operation-hint]")).to_have_count(0)
        self.assertEqual(export.get_attribute("title"), previous_title)
        expect(calculation).to_be_visible()
        expect(calculation).to_have_text("Обновляем сводку…")
        expect(export).to_be_enabled()
        page.evaluate("s1.setAttribute('aria-busy','false')")
        expect(calculation).to_be_hidden()
        expect(page.locator("#appActivity")).to_be_hidden()

    def test_read_notices_do_not_move_the_report_or_filters(self):
        self.open()
        page = self.page
        activity = page.locator("#appActivity")
        for width in (720, 1440):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 880})
                expect(activity).to_be_hidden()
                card = page.locator("#s1 .metric-card").first
                expect(card).to_be_visible()
                start = card.bounding_box()
                page.evaluate("s1.setAttribute('aria-busy','true')")
                expect(activity).to_contain_text("Обновляем сводку")
                expect(activity).to_be_in_viewport(ratio=1)
                self.assertAlmostEqual(card.bounding_box()["y"], start["y"], delta=1)
                page.evaluate("s1.setAttribute('aria-busy','false')")
                expect(activity).to_be_hidden()
                self.assertAlmostEqual(card.bounding_box()["y"], start["y"], delta=1)
                # Preparing the index used to add a row below the header,
                # even when ordinary reads already floated over the page.
                page.evaluate("""() => {
                    const original = __TAURI__.core.invoke;
                    __TAURI__.core.invoke = (cmd,args) => {
                        if (cmd !== 'native_analysis_index_page') return original(cmd,args);
                        __TAURI__.core.invoke = original;
                        return new Promise(resolve => window.finishIndex = () => resolve([]));
                    };
                    window.indexRead = desktopAPI.nativeAnalysisIndexPage(1,'day');
                }""")
                expect(activity).to_contain_text("Подготавливаем отчёты")
                expect(activity).to_be_in_viewport(ratio=1)
                self.assertEqual(card.bounding_box(), start)
                activity.locator(".status-dismiss").click()
                expect(activity).to_be_hidden()
                self.assertEqual(card.bounding_box(), start)
                page.evaluate("finishIndex();indexRead")
                expect(activity).to_be_hidden()
                self.assertEqual(card.bounding_box(), start)

    def test_activity_at_startup_and_overlapping_commands(self):
        page = self.page
        page.emulate_media(reduced_motion="reduce")
        self.before_start("""{
            const invoke = window.__TAURI__.core.invoke;
            window.delayed = {};
            window.__TAURI__.core.invoke = async (name, args) => {
                if (name === 'shared_workspace_status' && !delayed.start) {
                    await new Promise(resolve => delayed.start = resolve);
                }
                return invoke(name, args);
            };
        }""", target="tauri-shared-workspace.js")
        page.goto("https://desktop.local.test/")
        activity = page.locator("#appActivity")
        expect(activity).to_have_count(1)
        expect(activity).to_contain_text("Открываем базу")
        expect(activity).to_be_in_viewport()
        page.evaluate("delayed.start()")
        self.assertTrue(page.evaluate("window.appReady"))
        expect(activity).to_be_hidden()
        page.locator("#refSettings").click()
        page.set_viewport_size({"width": 720, "height": 530})
        back = page.locator("#backBtn")
        back.focus()
        before = back.bounding_box()
        page.evaluate("""() => {
            const original = __TAURI__.core.invoke;
            __TAURI__.core.invoke = (cmd,args) => {
                if (!['native_daily_structure','reference_summary_csv'].includes(cmd)) {
                    return original(cmd,args);
                }
                return new Promise((resolve,reject) => delayed[cmd]={resolve,reject});
            };
            window.reading = desktopAPI.nativeDailyStructure({});
            window.writing = desktopAPI.referenceSummaryCsv({},'fixture.csv')
                .catch(e=>e.message);
        }""")
        expect(activity).to_contain_text("Экспортируем CSV")
        expect(activity).to_be_in_viewport(ratio=1)
        expect(back).to_be_focused()
        self.assertTrue(activity.evaluate("""el => {
            const r = el.getBoundingClientRect();
            const tabs = document.querySelectorAll('#managementTabs button,#backBtn');
            return r.height >= 30 && r.width >= 250 &&
                getComputedStyle(el).position==='fixed' &&
                Array.from(tabs).filter(t=>t.offsetHeight).every(t=>t.getBoundingClientRect().bottom<=r.top) &&
                getComputedStyle(el.querySelector('.app-activity-spinner')).animationName==='none';
        }"""))
        self.assertEqual(back.bounding_box(), before)
        page.evaluate("delayed.reference_summary_csv.reject(Error('synthetic failure'))")
        self.assertEqual(page.evaluate("writing"), "synthetic failure")
        expect(activity).to_contain_text("Рассчитываем состав работ")
        expect(activity).to_be_in_viewport()
        self.assertEqual(back.bounding_box(), before)
        page.evaluate("delayed.native_daily_structure.resolve([]);reading")
        expect(activity).to_be_hidden()
        expect(back).to_be_focused()
        self.assertEqual(back.bounding_box(), before)

    def test_activity_tracks_refresh_and_waits_for_cancelled_graph(self):
        self.open()
        page = self.page
        activity = page.locator("#appActivity")
        page.evaluate("""() => {
            const original = __TAURI__.core.invoke;
            window.holds = {};
            __TAURI__.core.invoke = async (name, args) => {
                if (name === 'shared_workspace_sync') {
                    await new Promise(resolve=>holds.finishSync=resolve);
                }
                if (name === 'native_daily_analysis_trends') {
                    args.control.onmessage('cancel-test-chart');
                    await new Promise(resolve=>holds.finishChart=resolve);
                    throw Error('cancelled');
                }
                return original(name,args);
            };
            document.querySelector('#sharedWorkspaceRetry').click();
        }""")
        expect(activity).to_contain_text("Обновляем данные общей базы")
        expect(activity).to_be_in_viewport()
        page.evaluate("holds.finishSync()")
        expect(activity).to_be_hidden()
        page.evaluate("""() => {
            holds.controller=new AbortController();
            holds.chart=desktopAPI.nativeDailyAnalysisTrends({},holds.controller.signal)
                .catch(e=>e.message);
        }""")
        expect(activity).to_contain_text("график")
        expect(activity).to_be_in_viewport()
        page.evaluate("holds.controller.abort()")
        page.wait_for_function("fixture.cancellations.includes('cancel-test-chart')")
        expect(activity).to_be_visible()
        page.evaluate("holds.finishChart()")
        self.assertEqual(page.evaluate("holds.chart"), "cancelled")
        expect(activity).to_be_hidden()

    def test_analytics_explanations_follow_filters(self):
        self.open()
        page = self.page
        for panel, text in [
            ("structurePanel", "Доля каждой услуги"),
            ("usualPanel", "Сравнение выбранных работ"),
            ("regularityPanel", "Частота показывает"),
        ]:
            page.evaluate("key=>referenceDesktop.openPanel(key)", panel)
            settings = page.locator("#" + panel + " .detail-settings")
            fields = settings.locator(".extended-filters")
            note = settings.locator("p.muted", has_text=text)
            expect(note).to_be_visible()
            expect(fields).to_have_attribute("aria-describedby", panel + "Explanation")
            for width in (720, 1320):
                page.set_viewport_size({"width": width, "height": 900})
                above, below = fields.bounding_box(), note.bounding_box()
                self.assertGreaterEqual(below["y"] - above["y"] - above["height"], 6)
            if panel == "structurePanel":
                fields.get_by_role("button", name="Топ-20").click()
                expect(page.locator("#structureLimit")).to_have_value("20")
            elif panel == "usualPanel":
                fields.locator("#usualWindow8").click()
                expect(page.locator("#usualWindow")).to_have_value("8")
            else:
                fields.locator("#regularityGap").fill("6")
                fields.locator("#regularityGap").press("Tab")
                expect(fields.locator("#regularityGap")).to_have_value("6")

    def test_dismissible_error_does_not_cover_back_in_management(self):
        self.open()
        page = self.page
        page.locator("#refSettings").click()
        page.evaluate("showDesktopNotice('Получена некорректная страница.', 'error')")
        notice = page.locator("#flash")
        expect(notice).to_be_visible()
        for width in (720, 1100, 1440):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 910})
                back = page.locator("#backBtn")
                expect(back).to_be_in_viewport()
                self.assertTrue(
                    back.evaluate("""button => {
                    const a = button.getBoundingClientRect();
                    const b = document.querySelector('#flash').getBoundingClientRect();
                    return a.right <= b.left || a.left >= b.right || a.bottom <= b.top || a.top >= b.bottom;
                }""")
                )
                tabs = page.locator("#managementTabs button:visible")
                self.assertGreater(tabs.count(), 0)
                self.assertTrue(tabs.evaluate_all("""buttons => {
                    const b = document.querySelector('#flash').getBoundingClientRect();
                    return buttons.every(button => {
                        const a = button.getBoundingClientRect();
                        return a.bottom <= b.top || a.top >= b.bottom || a.right <= b.left || a.left >= b.right;
                    });
                }"""))
        page.locator("#backBtn").click(timeout=2000)
        expect(page.locator("#storage")).to_be_hidden()

    def test_presets_persist_and_allow_the_existing_custom_palette(self):
        self.open()
        page = self.page
        page.locator("#refSettings").click()
        root = page.locator("#refRoot")
        for theme in ("light", "dark"):
            page.locator(
                f'input[name="appearanceThemeChoice"][value="{theme}"]'
            ).check()
            radii = set()
            for key in ("neon", "glass", "paper"):
                with self.subTest(theme=theme, key=key):
                    option = page.locator(f'#styleChoices [data-preset="{key}"]')
                    option.click()
                    expect(option).to_have_attribute("aria-pressed", "true")
                    expect(
                        page.locator('#styleChoices [aria-pressed="true"]')
                    ).to_have_count(1)
                    expect(root).to_have_attribute("data-theme", theme)
                    expect(root).to_have_attribute("data-design", key)
                    expect(root).to_have_attribute("data-palette", key)
                    radii.add(
                        page.locator("#storage .appearance-category").evaluate(
                            "x => getComputedStyle(x).borderRadius"
                        )
                    )
            self.assertEqual(len(radii), 3)
        page.reload()
        self.assertTrue(page.evaluate("window.appReady"))
        expect(root).to_have_attribute("data-design", "paper")
        page.locator("#refSettings").click()
        expect(page.locator('#styleChoices [data-preset="paper"]')).to_have_attribute(
            "aria-pressed", "true"
        )
        page.locator("#appearancePalette").select_option("minimal")
        expect(page.locator('#styleChoices [aria-pressed="true"]')).to_have_count(0)
        expect(root).to_have_attribute("data-design", "paper")
        expect(root).to_have_attribute("data-palette", "minimal")

    def test_comparison_observations_switch_without_a_new_read_and_clear_on_failure(
        self,
    ):
        self.page.add_init_script("""{
          const call=__TAURI__.core.invoke.bind(__TAURI__.core);
          __TAURI__.core.invoke=async (name,args) => {
            const reply=await call(name,args);
            if(name==='native_analysis_compare'){
              reply.divisions[0].before_observed=false;
              reply.divisions[1].amount.base=-200;
              reply.divisions[1].before_complete=false;
              const [missing,partial]=reply.organization_ranges.before;
              missing.complete=false;
              missing.available_total={amount:null,count:null,average:null};
              partial.available_total.amount=-200;
              partial.complete=false;
              reply.organization_ranges.after[0].available_total.amount=0;
              reply.organization_ranges.after[0].available_total.count=12;
            }
            return reply;
          };
        }""")
        self.open()
        page = self.page
        bars = page.locator("#divisionChart .plot-pair")
        expect(bars).to_have_count(4)
        expect(bars.first).to_contain_text("—0")
        expect(
            bars.nth(1).locator("[data-down=true][data-partial=true]")
        ).to_have_count(1)
        bars.first.focus()
        tip = bars.first.locator(".plot-tip")
        expect(tip).to_contain_text("Нет данных")
        expect(tip).to_contain_text("0,00")
        page.keyboard.press("Escape")
        expect(tip).to_have_count(0)
        reads = 'fixture.calls.filter(x=>["native_analysis_compare","native_analysis_organizations"].includes(x.command)).length'
        before = page.evaluate(reads)
        page.locator("#divisionChart").get_by_role("button", name="Количество").click()
        bars.first.focus()
        expect(tip).to_contain_text("12")
        self.assertEqual(page.evaluate(reads), before)
        page.evaluate('referenceResults.failScopeChange("Данные больше недоступны")')
        expect(page.locator("#divisionChart")).to_be_empty()
        expect(page.locator("#s1 .quality-notice")).to_contain_text(
            "Данные больше недоступны"
        )

    def test_empty_database_offers_real_import_only(self):
        self.page.add_init_script("""{
          const call=__TAURI__.core.invoke.bind(__TAURI__.core);
          __TAURI__.core.invoke=async (name,args) => {
            if(name==='native_settings_bootstrap')return {revision:7,org_names:['А','Б','В','Г'],reports:0,groups:0};
            if(name==='unified_period_options')return {rows:[],min:null,max:null,total_rows:0,next:null};
            return call(name,args);
          };
        }""")
        self.open()
        page = self.page
        expect(page.locator("#summaryEmpty")).to_be_visible()
        expect(page.locator('[data-page="s1"]')).to_have_attribute(
            "aria-current", "page"
        )
        expect(page.locator("#divisionChart")).to_be_hidden()
        expect(page.locator("#s1 .metrics-grid")).to_be_hidden()
        page.locator("#summaryImport").click()
        expect(page.locator("#upload")).to_be_visible()
        page.locator("#backBtn").click()
        expect(page.locator("#summaryImport")).to_be_focused()
        page.locator("#toolsPage").evaluate(
            "el => el.scrollIntoView({block:'start',behavior:'instant'})"
        )
        before = page.evaluate("window.scrollY")
        page.locator('#analyticsTabs [data-section="structurePanel"]').click()
        expect(page.locator("#structurePanel")).to_be_visible()
        self.assertAlmostEqual(page.evaluate("window.scrollY"), before, delta=2)


class WorkspaceWithoutReact(unittest.TestCase):
    serve = Workspace.serve
    setUp = Workspace.setUp
    tearDown = Workspace.tearDown
    open = Workspace.open

    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, {"ANALIZ_WORKSPACE": "0"}):
            browser.PeriodDynamics.setUpClass.__func__(cls)

    def test_both_screens_and_tools_work_without_workspace_assets(self):
        self.open()
        page = self.page
        self.assertFalse(page.evaluate("Boolean(window.analizWorkspace)"))
        expect(page.locator("#refRoot")).to_have_attribute("data-basic-navigation", "")
        for width in (1440, 720):
            with self.subTest(width=width):
                page.set_viewport_size({"width": width, "height": 780})
                page.locator('[data-page="s2"]').click()
                expect(page.locator("#s2")).to_be_visible()
                page.locator('[data-page="s1"]').click()
                expect(page.locator("#s1 .metric-card")).to_have_count(3)
                page.locator('[data-page="comparison"]').click()
                expect(page.locator("#comparison")).to_be_visible()
                page.locator("#refSettings").click()
                expect(page.locator("#storage")).to_be_visible()
                expect(page.locator("#managementTabs button:visible")).to_have_count(4)
                self.assertTrue(
                    page.evaluate("document.documentElement.scrollWidth <= innerWidth")
                )
                page.locator("#backBtn").click()
                expect(page.locator("#comparison")).to_be_visible()
