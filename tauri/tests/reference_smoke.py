"""Exercise the installed report shell through its normal visible user routes.

Called by windows_smoke.py on an isolated installed WebView2, both before and
after real synthetic XLSX import. Never replace native APIs or write storage.
"""

import json
import re
from datetime import date, timedelta
from pathlib import Path

from playwright.sync_api import expect
from reference_data_smoke import select_filter_period
from reference_shell_controls import TIMEOUT, ReferenceShell
from reference_shell_layout import (
    check_filter_placement,
    check_shell_layout,
    check_sticky_table_header,
)
from shared_period_controls import common_filters, common_period


def restore_viewport(page, viewport, native_size):
    # Restore the native window dimensions before clearing responsive emulation.
    page.set_viewport_size(viewport or native_size)
    if viewport is None:
        session = page.context.new_cdp_session(page)
        try:
            session.send("Emulation.clearDeviceMetricsOverride")
        finally:
            session.detach()


def check_group_action_spacing(page, group, output):
    """Measure the expanded group header and its real action buttons."""
    theme = page.locator("#appearanceTheme")
    size = page.locator("#appearanceSize")
    original_theme, original_size = theme.input_value(), size.input_value()
    original_viewport = page.viewport_size
    native_size = page.evaluate("({width:innerWidth,height:innerHeight})")
    summary = group.locator(":scope > summary")
    actions = group.locator(":scope > .group-heading-actions")
    buttons = actions.get_by_role("button")
    expect(buttons).to_have_text(
        [
            "Изменить состав",
            "Создать подгруппу",
            "Переименовать",
            "Переместить",
            "Удалить",
        ]
    )
    cases = []
    try:
        for color in ("light", "dark"):
            theme.select_option(color, force=True)
            expect(page.locator("#refRoot")).to_have_attribute("data-theme", color)
            for scale in ("80", "90", "standard"):
                size.select_option(scale, force=True)
                expect(page.locator("#refRoot")).to_have_attribute(
                    "data-ui-size", scale
                )
                for width, height in ((1016, 574), (720, 530)):
                    page.set_viewport_size({"width": width, "height": height})
                    page.evaluate(
                        "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"
                    )
                    group.evaluate(
                        "el => el.scrollIntoView({block:'center',behavior:'instant'})"
                    )
                    summary.focus()
                    for button in buttons.all():
                        page.keyboard.press("Tab")
                        expect(button).to_be_focused()
                        assert button.evaluate("""el => {
                            const style = getComputedStyle(el);
                            return el.matches(':focus-visible') &&
                                ((style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0) ||
                                 style.boxShadow !== 'none');
                        }"""), button.inner_text()
                    metrics = actions.evaluate("""panel => {
                        const bounds = panel.getBoundingClientRect();
                        const bottom = panel.previousElementSibling.getBoundingClientRect().bottom;
                        const token = parseFloat(getComputedStyle(panel).getPropertyValue('--figma-gap-xs'));
                        const labels = [...panel.querySelectorAll('button')];
                        const boxes = labels.map(button => button.getBoundingClientRect());
                        const visible = boxes.every(({left, right, top, bottom}, i) =>
                            left >= Math.max(0, bounds.left) - .5 &&
                            right <= Math.min(innerWidth, bounds.right) + .5 &&
                            top >= 0 && bottom <= innerHeight &&
                            labels[i].contains(document.elementFromPoint((left + right) / 2, (top + bottom) / 2)));
                        const overlap = boxes.some((a, i) => boxes.slice(i + 1).some(b =>
                            a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom));
                        return {gap: Math.min(...boxes.map(box => box.top)) - bottom,
                            expectedGap: token * panel.currentCSSZoom, visible, overlap,
                            rows: boxes.reduce((rows, box) => {
                                const y = Math.round(box.top);
                                rows[y] = (rows[y] || 0) + 1;
                                return rows;
                            }, {}), buttons: boxes.map(({width,height}) => [width,height])};
                    }""")
                    metrics["rows"] = list(metrics["rows"].values())
                    cases.append(
                        dict(
                            theme=color,
                            scale=scale,
                            viewport=[width, height],
                            **metrics,
                        )
                    )
                    page.screenshot(
                        path=str(
                            output
                            / f"reference-group-actions-{color}-{scale}-{width}.png"
                        )
                    )
    finally:
        theme.select_option(original_theme, force=True)
        size.select_option(original_size, force=True)
        restore_viewport(page, original_viewport, native_size)
    (output / "reference-group-actions-layout.json").write_text(
        json.dumps(cases, indent=2), encoding="utf-8"
    )
    for case in cases:
        assert abs(case["gap"] - case["expectedGap"]) <= 1, case
        assert case["visible"] and not case["overlap"], case
        if case["viewport"][0] == 720 and case["scale"] == "standard":
            assert len(case["rows"]) > 1, case


def check_group_audit_scroll(page, output, prefix):
    """Measure the real audit table in the installed renderer, without writing SQLite."""
    table = page.locator("#groupAuditResults .audit-table")
    expect(table).to_be_visible(timeout=TIMEOUT)
    expect(table.locator("tbody tr").first).to_be_visible(timeout=TIMEOUT)
    theme = page.locator("#appearanceTheme")
    size = page.locator("#appearanceSize")
    original_theme, original_size = theme.input_value(), size.input_value()
    original_viewport = page.viewport_size
    native_size = page.evaluate("({width:innerWidth,height:innerHeight})")
    original = table.evaluate("""table => ({
        width:table.style.minInlineSize, pageY:scrollY,
        x:table.parentElement.scrollLeft, y:table.parentElement.scrollTop
    })""")
    results = []
    try:
        page.set_viewport_size({"width": 720, "height": 530})
        # The installed workbook has only four distinct work names. Extend the
        # rendered fixture so table and scrollbar really overflow on every scale.
        table.evaluate("""table => {
            table.style.minInlineSize = '1000px';
            const body = table.tBodies[0], columns = table.tHead.rows[0].cells.length;
            for (let n = body.rows.length; n < 50; n++) {
                const row = body.insertRow();
                row.dataset.auditScrollFixture = '';
                for (let i = 0; i < columns; i++)
                    row.insertCell().textContent = i === 0 ? 'Синтетическая работа ' + (n + 1) : 'Тест';
            }
        }""")
        root = page.locator("#refRoot")
        for appearance in ("light", "dark"):
            theme.select_option(appearance, force=True)
            expect(root).to_have_attribute("data-theme", appearance)
            for scale in ("80", "90", "standard"):
                size.select_option(scale, force=True)
                expect(root).to_have_attribute("data-ui-size", scale)
                measured = table.evaluate("""async table => {
                    const frame = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
                    const viewport = table.parentElement, track = viewport.previousElementSibling;
                    const app = document.querySelector('#sharedHeader'), head = table.tHead;
                    const rect = node => node.getBoundingClientRect();
                    const position = () => {
                        const rail = rect(track), header = rect(head), view = rect(viewport);
                        return {pageY:scrollY, tableY:viewport.scrollTop, appBottom:rect(app).bottom,
                            viewportTop:view.top, railTop:rail.top, railBottom:rail.bottom, headTop:header.top,
                            visibleRows:Math.min(view.bottom,innerHeight)-header.bottom,
                            railHit:track.contains(document.elementFromPoint(
                                rail.left + rail.width / 2, rail.top + rail.height / 2))};
                    };
                    const moveTable = offset => scrollBy({
                        top:rect(viewport).top-rect(app).bottom-offset, behavior:'instant'
                    });
                    viewport.scrollTo({left:0,top:0,behavior:'instant'});
                    await frame();
                    const overflow = {x:viewport.scrollWidth-viewport.clientWidth,
                        y:viewport.scrollHeight-viewport.clientHeight};
                    if (!track.matches('.table-horizontal-scroll:not([hidden])') || overflow.x < 100 || overflow.y < 180)
                        throw Error('Audit scroll fixture did not overflow: '+JSON.stringify(overflow));
                    moveTable(64);
                    await frame();
                    const before = position();
                    moveTable(-42);
                    await frame();
                    const pageScroll = position();
                    viewport.scrollTo({top:160,behavior:'instant'});
                    await frame();
                    const tableScroll = position();
                    track.scrollTo({left:40,behavior:'instant'});
                    await frame();
                    const fromTrack = viewport.scrollLeft;
                    viewport.scrollTo({left:80,behavior:'instant'});
                    await frame();
                    return {width:innerWidth, height:innerHeight, rows:table.tBodies[0].rows.length, overflow,
                        before,pageScroll,tableScroll,fromTrack,fromTable:track.scrollLeft};
                }""")
                result = {"theme": appearance, "scale": scale, **measured}
                assert (result["width"], result["height"], result["rows"]) == (
                    720,
                    530,
                    50,
                ), result
                before, outer, inner = (
                    result["before"],
                    result["pageScroll"],
                    result["tableScroll"],
                )
                assert before["viewportTop"] > before["appBottom"] + 40, result
                assert (
                    outer["pageY"] > before["pageY"] + 90
                    and outer["viewportTop"] < outer["appBottom"] - 38
                ), result
                assert (
                    outer["pageY"] == inner["pageY"]
                    and outer["tableY"] == 0
                    and inner["tableY"] == 160
                ), result
                assert abs(inner["headTop"] - outer["headTop"]) <= 1, result
                for position in (before, outer, inner):
                    assert position["railHit"] and position["visibleRows"] > 60, result
                    assert position["railTop"] >= position["appBottom"] - 1, result
                    assert position["railBottom"] <= position["headTop"] + 1, result
                assert (
                    abs(result["fromTrack"] - 40) <= 1
                    and abs(result["fromTable"] - 80) <= 1
                ), result
                results.append(result)
                page.screenshot(
                    path=str(
                        output
                        / f"{prefix}-04-group-audit-scroll-{appearance}-{scale}.png"
                    )
                )
    finally:
        table.evaluate(
            """(table, width) => {
            table.style.minInlineSize = width;
            for (const row of table.querySelectorAll('[data-audit-scroll-fixture]')) row.remove();
        }""",
            original["width"],
        )
        size.select_option(original_size, force=True)
        theme.select_option(original_theme, force=True)
        restore_viewport(page, original_viewport, native_size)
        table.evaluate(
            """(table, original) => new Promise(done => requestAnimationFrame(() => {
            table.parentElement.scrollTo({left:original.x,top:original.y,behavior:'instant'});
            scrollTo({top:original.pageY,behavior:'instant'});
            requestAnimationFrame(done);
        }))""",
            original,
        )
    return results


def check_dynamics_scroll(page):
    results = page.evaluate("""async () => {
        const o=window.unifiedOriginal, chart=o.$('chartPanel'), tableRoot=o.$('dataTable');
        const plot=o.el('div',null,'metric-plot'), tableHost=o.el('div');
        for(const node of [plot,tableHost])node.style.inlineSize='min(100%, 620px)';
        const hidden=tableRoot.hidden;
        const periods=Array.from({length:35},(_,i)=>({
          type:'day',start:new Date(Date.UTC(2025,0,i+1)).toISOString().slice(0,10)
        }));
        const names=Array.from({length:10},(_,i)=>'Техническое обслуживание участка '+(i+1));
        const data=periods.map((_,i)=>new Map(names.map((name,j)=>[name,{count:i*j+1}])));
        const frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
        const charts=[];
        chart.append(plot);
        try {
          for(const [kind,direction] of [['line','vertical'],['bar','vertical'],['bar','horizontal']]){
            o.drawChart(periods,new Set(['Тест']),'count',plot,{
              categories:names,data,chart:kind,orientation:direction,limit:names.length,continuous:true
            });
            const scroll=plot.querySelector('.chart-plot-scroll,.horizontal-bar-scroll');
            const left=scroll.querySelector('[data-plot-axis=left] text');
            const top=scroll.querySelector('[data-plot-axis=top] text');
            const x=left.getBoundingClientRect().x,y=top?.getBoundingClientRect().y;
            scroll.scrollLeft=130;
            if(top)scroll.scrollTop=180;
            const immediate=left.getBoundingClientRect().x-x;
            await frame();
            const rows=new Map();
            for(const item of plot.querySelectorAll('.chart-legend > span')){
              rows.set(item.offsetTop,(rows.get(item.offsetTop)||0)+1);
            }
            charts.push({kind,direction,left:scroll.scrollLeft,top:scroll.scrollTop,
              axisX:left.getBoundingClientRect().x-x,immediate,axisY:top?top.getBoundingClientRect().y-y:null,
              marks:scroll.querySelectorAll(kind==='line'?'path.chart-series':'[data-chart-tooltip]').length,
              legend:[...rows.values()],
              page:!!plot.querySelector('[data-sql-scroll-host]')});
          }
          tableRoot.hidden=false;
          tableRoot.append(tableHost);
          o.makeTable(tableHost,'count','Период',['Работа / группа',...periods.map(p=>p.start)],
            Array.from({length:50},(_,i)=>[names[i%10],...periods.map(()=>100)]),{tableClass:'chart-work-table'});
          await frame();
          const scroll=tableHost.querySelector('.table-scroll');
          const track=tableHost.querySelector('.table-horizontal-scroll');
          // Adjacent DOMRects can differ by floating point noise at fractional DPI.
          const trackAbove=track.getBoundingClientRect().bottom-scroll.getBoundingClientRect().top<=0.01;
          const head=scroll.querySelector('thead'), first=scroll.querySelector('tbody td');
          const x=first.getBoundingClientRect().x, next=first.nextElementSibling;
          const nextX=next.getBoundingClientRect().x;
          track.scrollLeft=140;
          const trackTarget=track.scrollLeft;
          scroll.scrollTop=160;
          await frame();
          const fromTrack=scroll.scrollLeft;
          scroll.scrollLeft=195;
          const tableTarget=scroll.scrollLeft;
          await frame();
          return {charts,table:{position:scroll.scrollTop,first:first.getBoundingClientRect().x-x,
            next:next.getBoundingClientRect().x-nextX,
            trackAbove,trackTarget,tableTarget,fromTrack,fromTable:track.scrollLeft,
            head:head.getBoundingClientRect().top-scroll.getBoundingClientRect().top}};
        } finally {
          plot.remove();
          tableHost.remove();
          tableRoot.hidden=hidden;
        }
    }""")
    for chart in results["charts"]:
        assert (
            chart["marks"] == (10 if chart["kind"] == "line" else 350)
            and not chart["page"]
        ), chart
        assert (
            chart["left"] > 0
            and abs(chart["axisX"]) <= 1
            and abs(chart["immediate"]) <= 1
        ), chart
        assert sum(chart["legend"]) == 10 and max(chart["legend"]) <= 5, chart
        if chart["direction"] == "horizontal":
            assert chart["top"] > 0 and abs(chart["axisY"]) <= 1, chart
    _check_synced_table_scroll(results["table"])
    return results


def _check_synced_table_scroll(table):
    assert abs(table["position"] - 160) <= 1 and abs(table["first"]) <= 1, table
    # WebView2 snaps requested offsets to device pixels. The paired controls
    # must still agree exactly on the resulting position in both directions.
    assert abs(table["trackTarget"] - 140) <= 1, table
    assert abs(table["tableTarget"] - 195) <= 1, table
    assert (
        table["trackAbove"]
        and table["fromTrack"] == table["trackTarget"]
        and table["fromTable"] == table["tableTarget"]
    ), table
    assert abs(table["head"]) <= 2 and table["next"] < -50, table


def check_dense_vertical_bars(page):
    result = page.evaluate("""async () => {
        const o=window.unifiedOriginal,plot=o.el('div',null,'metric-plot');
        const periods=Array.from({length:365},(_,i)=>({
          type:'day',start:new Date(Date.UTC(2025,0,i+1)).toISOString().slice(0,10)
        }));
        const names=Array.from({length:50},(_,i)=>'Работа '+(i+1));
        const data=periods.map((_,i)=>new Map(names.map(name=>[name,{count:i===0?0:-i}])));
        const options={categories:names,data,chart:'bar',orientation:'vertical',limit:names.length,
          continuous:true,chartHeight:()=>420};
        const previousFocus=document.activeElement;
        o.$('chartPanel').append(plot);
        try {
          o.drawChart(periods,new Set(['Тест']),'count',plot,options);
          const wrap=plot.querySelector('.chart-plot-scroll'),svg=wrap.querySelector('svg');
          const paths=[...svg.querySelectorAll('path.chart-bar-series')];
          const mark=svg.querySelector('.chart-bar-cursor');
          if(!mark)return {paths:paths.length,marker:false};
          const press=key=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
          wrap.focus();
          press('Home');
          const first=mark.getAttribute('aria-label'),zero=mark.getAttribute('height');
          press('End');
          const last=mark.getAttribute('aria-label'),lastFocused=document.activeElement===mark;
          press('Home');
          wrap.scrollLeft=0;
          const rect=mark.getBoundingClientRect();
          svg.dispatchEvent(new PointerEvent('pointermove',{clientX:rect.x+rect.width/2,
            clientY:wrap.getBoundingClientRect().top+50,bubbles:true}));
          await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
          const tip=plot.querySelector('.chart-period-tooltip');
          return {paths:paths.length,fullYear:paths.every(path=>path.getAttribute('d').split('M').length===366),
            individualBars:svg.querySelectorAll('rect[data-chart-tooltip]').length,first,zero,last,lastFocused,
            tooltip:!tip.hidden&&tip.querySelector('strong').textContent,values:tip.querySelectorAll('b').length};
        } finally {
          plot.remove();
          previousFocus?.focus({preventScroll:true});
        }
    }""")
    assert result == {
        "paths": 50,
        "fullYear": True,
        "individualBars": 0,
        "first": "Работа 1 · 01.01.2025: 0",
        "zero": "1",
        "last": "Работа 50 · 31.12.2025: -364",
        "lastFocused": True,
        "tooltip": "01.01.2025",
        "values": 50,
    }, result
    return result


def check_dense_chart_interaction(page):
    results = page.evaluate("""async () => {
        const o=window.unifiedOriginal,plot=o.el('div',null,'metric-plot');
        plot.style.inlineSize='min(100%, 840px)';
        const periods=Array.from({length:365},(_,i)=>({
          type:'day',start:new Date(Date.UTC(2025,0,i+1)).toISOString().slice(0,10)
        }));
        const names=Array.from({length:8},(_,i)=>'Подразделение '+(i+1));
        const data=periods.map((_,i)=>new Map(names.map(name=>[name,{
          count:i===0?0:-i,amount:i===0?10:i*10
        }])));
        const options={continuous:true,periodSpacing:()=>30,chartHeight:()=>420};
        const frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
        const press=key=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
        const previousFocus=document.activeElement,previousChart=o.state.chart,results={};
        o.$('chartPanel').append(plot);
        try {
          o.drawChart(periods,new Set(names),'amount',plot,{
            ...options,chart:'line',categories:names,data,limit:names.length
          });
          const labels=[...plot.querySelectorAll('.chart-period-labels > g')];
          results.axis={labels:labels.length,overlap:labels.some((label,i)=>{
            if(!i)return false;
            const previous=labels[i-1].getBBox(),current=label.getBBox();
            return previous.x+previous.width>current.x;
          })};
          for(const [kind,direction] of [['ordinary','horizontal'],['combined','horizontal'],['combined','vertical']]){
            if(kind==='ordinary')o.drawChart(periods,new Set(names),'count',plot,{
              ...options,chart:'bar',orientation:direction,categories:names,data,limit:names.length
            });
            else{
              o.state.chart='bar';
              o.drawDepartments(periods,names,['count','amount'],data,plot,{...options,orientation:direction});
            }
            const wrap=plot.querySelector('.horizontal-bar-scroll,.chart-plot-scroll'),svg=wrap.querySelector('svg');
            const paths=[...svg.querySelectorAll('path.chart-bar-series')];
            const individualMarks=svg.querySelectorAll('[data-chart-tooltip]').length;
            wrap.focus();press('End');await frame();
            const marker=document.activeElement,last=marker.getAttribute('aria-label');
            press('Home');await frame();
            const first=marker.getAttribute('aria-label');
            const keyboardTip=o.$('chartTooltip').textContent;
            const keyboardTipVisible=!o.$('chartTooltip').hidden;
            const hasFocus=marker===document.activeElement&&marker.tagName==='rect';
            const result={paths:paths.length,individualMarks,hasFocus,first,last,
              complete:paths.every(path=>path.getAttribute('d').split('M').length===366)};
            if(direction==='horizontal'){
              result.keyboardTip=keyboardTip;result.keyboardTipVisible=keyboardTipVisible;
              // Scroll to the second period and hit a negative bar on its packed path.
              const nextPeriod=wrap.querySelectorAll('[data-plot-axis=left] text')[1];
              wrap.scrollTop=Number(nextPeriod.getAttribute('y'))-80;
              await frame();
              const axis=wrap.querySelector('[data-plot-axis=top] rect').getBoundingClientRect();
              const g=svg.getScreenCTM(),y=Number(nextPeriod.getAttribute('y'))-14+(kind==='ordinary'?27:9);
              const path=paths[0],bounds=wrap.getBoundingClientRect();
              const cy=y*g.d+g.f;
              for(let cx=Math.max(bounds.left,axis.left)+160;cx<bounds.right;cx+=0.5){
                if(document.elementFromPoint(cx,cy)!==path)continue;
                path.dispatchEvent(new PointerEvent('pointermove',{clientX:cx,clientY:cy,bubbles:true}));
                result.pointerTip=!o.$('chartTooltip').hidden&&o.$('chartTooltip').textContent;
                break;
              }
            }
            results[kind+'-'+direction]=result;
          }
          return results;
        } finally {
          plot.remove();o.state.chart=previousChart;
          previousFocus?.focus({preventScroll:true});
        }
    }""")
    assert results["axis"] == {"labels": 182, "overlap": False}, results
    for mode, result in results.items():
        if mode == "axis":
            continue
        assert result["paths"] == (8 if mode == "ordinary-horizontal" else 16), result
        assert (
            result["complete"] and result["hasFocus"] and result["individualMarks"] == 0
        ), result
        assert "01.01.2025: 0" in result["first"] and "31.12.2025:" in result["last"], (
            result
        )
        if mode.endswith("horizontal"):
            assert (
                result["keyboardTipVisible"]
                and result["keyboardTip"] == result["first"]
            ), result
            assert "02.01.2025: -1" in result.get("pointerTip", ""), result
    return results


def measure_compact_lines(page):
    results = page.evaluate("""async () => {
        const o=window.unifiedOriginal, plot=o.el('div',null,'metric-plot');
        plot.style.inlineSize='min(100%, 840px)';
        const periods=Array.from({length:124},(_,i)=>({
          type:'day',start:new Date(Date.UTC(2025,0,i+1)).toISOString().slice(0,10)
        }));
        const names=Array.from({length:50},(_,i)=>'Работа '+(i+1));
        const data=periods.map((_,i)=>new Map(names.map((name,j)=>[
          name,{count:i===17?null:i===0?0:((j+1)*i)%43}
        ])));
        const options={categories:names,data,chart:'line',limit:names.length,continuous:true};
        const results={current:{times:[]},compact:{times:[]}};
        const series=compactLine=>o.drawChart(periods,new Set(['Тест']),'count',plot,compactLine?options:{...options,compactLine:false});
        function measure(compactLine){
          const sample=results[compactLine?'compact':'current'],start=performance.now();
          series(compactLine);
          const svg=plot.querySelector('svg');
          svg.getBoundingClientRect();
          sample.times.push(performance.now()-start);
          sample.nodes=svg.querySelectorAll('*').length;
        }
        o.$('chartPanel').append(plot);
        const focused=document.activeElement;
        try {
          series(false);series(true);
          for(let round=0;round<7;round++)for(const compact of round%2?[true,false]:[false,true])measure(compact);
          for(const sample of Object.values(results))sample.medianMs=sample.times.toSorted((a,b)=>a-b)[3];
          const svg=plot.querySelector('svg'),paths=[...svg.querySelectorAll('path.chart-series')];
          results.paths=paths.length;
          results.breaks=paths.every(path=>path.getAttribute('d').split('M').length===3);
          const wrap=svg.parentElement;
          wrap.focus();
          const press=key=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
          press('Home');
          results.zero=document.activeElement.getAttribute('aria-label');
          press('End');
          results.last=document.activeElement.getAttribute('aria-label');
          press('Home');
          const mark=document.activeElement.getBoundingClientRect();
          const y=wrap.getBoundingClientRect().top+50;
          svg.dispatchEvent(new PointerEvent('pointermove',{clientX:mark.x+mark.width/2,clientY:y,bubbles:true}));
          const frame=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
          await frame();
          const tip=plot.querySelector('.chart-period-tooltip');
          const first=tip.querySelector('strong').textContent;
          const bounds=tip.getBoundingClientRect();
          results.pointer={first,rows:tip.querySelectorAll('b').length,
            allZero:[...tip.querySelectorAll('b')].every(value=>value.textContent==='0')};
          wrap.scrollLeft+=200;
          await frame();
          const after=tip.getBoundingClientRect();
          results.scroll={visible:!tip.hidden,guide:svg.querySelector('.chart-period-guide').getAttribute('visibility'),
            changed:tip.querySelector('strong').textContent!==first,x:after.x-bounds.x,y:after.y-bounds.y};
          const labels='.chart-period-labels title';
          results.fullLabels=svg.querySelectorAll(labels).length;
          o.drawChart(periods,new Set(['Тест']),'count',plot,{...options,periodSpacing:()=>24,
            pointNotice:i=>i<2?'Неполные данные':''});
          const dense=plot.querySelector('svg[data-period-cursor]');
          const visible=new Set([...dense.querySelectorAll(labels)].map(node=>node.textContent));
          const index=periods.findIndex(period=>!visible.has(o.displayPeriod(period)));
          if(index>=0){
            const matrix=dense.getScreenCTM();
            const left=Number(dense.parentElement.querySelector('[data-plot-axis="left"] rect').getAttribute('width'));
            const at=new DOMPoint(left+24*(index+.5),50).matrixTransform(matrix);
            dense.dispatchEvent(new PointerEvent('pointermove',{clientX:at.x,clientY:at.y,bubbles:true}));
            await frame();
            const denseTip=plot.querySelector('.chart-period-tooltip');
            results.dense={labels:visible.size,expected:o.displayPeriod(periods[index]),
              hovered:denseTip.hidden?null:denseTip.querySelector('strong').textContent,
              notice:denseTip.querySelector('p')?.textContent};
          }
          return results;
        } finally {
          plot.remove();
          focused?.focus({preventScroll:true});
        }
    }""")
    assert results["paths"] == 50 and results["breaks"], results
    assert results["zero"].endswith(": 0") and results["last"] != results["zero"], (
        results
    )
    assert results["pointer"]["first"] in results["zero"], results
    assert results["pointer"]["rows"] == 50 and results["pointer"]["allZero"], results
    assert results["scroll"] == {
        "visible": True,
        "guide": "visible",
        "changed": True,
        "x": 0,
        "y": 0,
    }, results
    assert (
        results["fullLabels"] == 124
        and 0 < results["dense"]["labels"] < results["fullLabels"]
    ), results
    assert results["dense"]["hovered"] == results["dense"]["expected"], results
    assert results["dense"]["notice"] == "Неполные данные", results
    assert results["compact"]["nodes"] < results["current"]["nodes"] / 4, results
    return results


def compact_line_values(region):
    return region.evaluate("""wrap => {
      wrap.focus({preventScroll:true});
      const points=[];
      const press=key=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
      press('Home');
      let previous;
      // Each position in these small import fixtures has a distinct label or x/y coordinate.
      for(let i=0;i<50;i++){
        const mark=document.activeElement,label=mark.getAttribute('aria-label');
        const position=[label,mark.getAttribute('cx'),mark.getAttribute('cy')].join('|');
        if(position===previous)break;
        if(mark.matches('.chart-line-cursor'))points.push(label);
        previous=position;
        press('ArrowRight');
      }
      wrap.focus({preventScroll:true});
      return points;
    }""")


def check_compact_print(page, output):
    button = page.get_by_role(
        "button", name="Печать графиков / PDF", include_hidden=True
    )
    expect(button).to_be_visible()
    page.emulate_media(media="print")
    try:
        result = button.evaluate("""button => {
          const realPrint=window.print;
          let result;
          window.print=()=>{
            const root=document.querySelector('#referencePrintDocument');
            const sheets=[...root.querySelectorAll('.print-line-chart')];
            result={visible:root.getBoundingClientRect().width>0,
              contained:sheets.every(svg=>svg.getBoundingClientRect().right<=root.getBoundingClientRect().right+1),
              rendered:sheets.every(svg=>[...svg.querySelectorAll('use')].every(use=>use.getBBox().width>0)),
              dates:root.textContent,paths:[...root.querySelectorAll('path.chart-series')].map(path=>path.getAttribute('d')),
              cursor:!!root.querySelector('.chart-line-cursor')};
            window.__printedCompactLine=root.cloneNode(true);
          };
          try{button.click();}finally{window.print=realPrint;}
          return {...result,clean:!document.querySelector('#referencePrintDocument')&&!document.body.dataset.referencePrint};
        }""")
        assert (
            result["visible"]
            and result["contained"]
            and result["rendered"]
            and result["clean"]
        ), result
        assert (
            not result["cursor"]
            and result["paths"]
            and all(path.count("M") == 2 for path in result["paths"])
        ), result
        assert "02.01.2019" in result["dates"] and "03.01.2019" in result["dates"], (
            result
        )
        page.evaluate("""() => {
          document.body.append(window.__printedCompactLine);
          document.body.dataset.referencePrint='document';
        }""")
        page.screenshot(path=str(output / "windows-compact-line-print.png"))
    finally:
        page.evaluate("""() => {
          window.__printedCompactLine?.remove();delete window.__printedCompactLine;
          delete document.body.dataset.referencePrint;
        }""")
        page.emulate_media(media="screen")


def _check_summary(ui):
    page = ui.page
    expect(page.locator("#sharedHeader")).to_be_visible(timeout=TIMEOUT)
    expect(page.locator("#s1")).to_be_visible(timeout=TIMEOUT)
    expect(page.locator("#s2")).not_to_be_visible()
    ui.panel("chartPanel")
    expect(
        page.get_by_role("button", name="Открыть подробную аналитику")
    ).to_have_count(0)
    top_fold = page.locator("#reportShell .filter-fold")
    if not ui.screenshot_scope:
        expect(top_fold).to_have_js_property("open", False)
        expect(
            page.locator("#s1 .metrics-grid" if ui.has_reports else "#summaryEmpty")
        ).to_be_in_viewport()
        assert page.locator("#s1 h1").evaluate(
            "el => parseFloat(getComputedStyle(el).fontSize) <= 28"
        )
    assert page.evaluate("window.unifiedUI.snapshot.reports > 0") is bool(
        ui.has_reports
    )
    assert "Демоданные" not in page.locator("#sharedHeader").inner_text()
    # The installed route uses the existing native document, never an iframe importer.
    expect(page.locator("#toolsFrame")).to_have_count(0)
    if ui.has_reports:
        # The last report may fall in a partial calendar week (31 December
        # 2024 is a Tuesday). Use the preceding complete week for real row
        # drilldowns; partial and empty intervals have separate data checks.
        start = date.fromisoformat(
            page.evaluate("window.referenceFilters.scope.displayFrom")
        )
        common_period(page, "Неделя", (start - timedelta(days=7)).isoformat())
    else:
        common_filters(page)
        expect(top_fold.locator("[data-period-status]")).to_have_text(
            "Нет дневных отчётов."
        )
        expect(top_fold.locator("[data-apply-filters]")).to_be_disabled()
        top_fold.locator(":scope > summary").click()
    # Preserve the initial overview, including the header, before any panel scroll.
    page.evaluate("window.scrollTo(0, 0)")
    page.locator("#sharedHeader").scroll_into_view_if_needed()
    ui.record("01-summary", page.locator("body"), scroll=False)


def _check_summary_quality(ui):
    page = ui.page
    for selector in ["#s1 .metric-sample", "#s1 .quality-notice > button"]:
        source = page.locator(selector).first
        if not source.count() or not source.is_visible():
            continue
        source.click()
        quality = page.locator("#sheet")
        ui.modal(quality)
        if "metric-sample" in selector:
            expect(
                quality.get_by_role("heading", name="Состав сравнения", exact=True)
            ).to_be_visible()
            ui.record("01-comparison-sample", quality)
            quality.get_by_role("button", name="Проверить отчёты", exact=True).click()
        expect(quality.locator(".coverage-matrix")).to_be_visible(timeout=TIMEOUT)
        ui.record(
            "01-quality-" + ("sample" if "metric-sample" in selector else "notice"),
            quality,
        )
        ui.close_sheet(source)


def _check_group_editor_and_audit(ui):
    page = ui.page
    page.locator("#createGroup").click()
    expect(page.locator("#groupEditor")).to_have_attribute("open", "")
    ui.focused(page.locator("#groupName"))
    page.locator("#groupName").fill("Черновик проверки интерфейса")
    ui.record("04-group-editor", page.locator("#groups"))
    page.locator("#resetGroup").click()
    expect(page.locator("#groupName")).to_have_value("")
    page.locator("#groupEditor").get_by_role(
        "button", name="Отмена", exact=True
    ).click()
    expect(page.locator("#groupEditor")).to_be_hidden()
    ui.focused(page.locator("#createGroup"))
    if not page.locator("#groupAuditPanel").evaluate("(node) => node.open"):
        page.locator("#groupAuditPanel > summary").click()
    if page.evaluate("Boolean(window.unifiedUI.scope)"):
        coverage = page.locator("#groupAuditCoverage")
        count = coverage.get_by_text(re.compile(r"^Найдено:\s*\d+$"))
        expect(count).to_be_visible(timeout=TIMEOUT)
        audit_total = int(count.inner_text().split(":", 1)[1])
        pager = page.locator('[data-sql-pager="groupAuditResults"] [data-page-range]')
        if audit_total:
            expect(pager).to_be_visible(timeout=TIMEOUT)
        else:
            expect(pager).to_have_count(0)
        ui.export_available(
            "#groupAuditExportCsv",
            audit_total > 0,
            "04-group-audit-csv-availability",
        )
    else:
        expect(page.locator("#groupAuditCoverage")).to_have_text(
            "Выберите корректный период в аналитике.", timeout=TIMEOUT
        )
        ui.export_available(
            "#groupAuditExportCsv", False, "04-group-audit-csv-availability"
        )
    ui.record("04-group-audit", page.locator("#groups"))
    if ui.has_reports and ui.screenshot_scope == "720px":
        ui.inventory.append(
            {
                "step": "04-group-audit-scroll",
                "cases": check_group_audit_scroll(page, ui.output, ui.prefix),
            }
        )
    if not page.locator("#groupCatalog").evaluate("(node) => node.open"):
        page.locator("#groupCatalog > summary").click()
    ui.record("04-group-catalog", page.locator("#groups"))


def _check_management(ui):
    page = ui.page
    expect(page.locator("#refData,#refWorkspaceDialog")).to_have_count(0)
    for target in ("upload", "groups", "storage"):
        trigger = ui.open_management(target)
        ui.panel(target)
        ui.record("04-menu-" + target, page.locator("#toolsPage"))
        if target == "upload":
            ui.quality_controls()
        if target == "groups":
            _check_group_editor_and_audit(ui)
        # Menu actions disappear when the menu closes, so closure must focus
        # the durable Data trigger rather than a detached menu child.
        ui.check_disclosures(page.locator("#" + target), "04-management-disclosures")
        ui.close_panel(trigger)


def _check_import_mapping(ui):
    page = ui.page
    layouts = page.locator("#importLayoutChoices")
    shared_names = layouts.locator('[data-layout="daily-wide"]')
    repeated_names = layouts.locator('[data-layout="legacy"]')
    expect(layouts.get_by_role("button")).to_have_count(2)
    expect(page.locator("#importFormat")).to_be_hidden()
    if not page.locator("#importFormat").input_value():
        expect(page.locator("#importAdvanced")).to_be_hidden()
    repeated_names.click()
    expect(page.locator("#importAdvanced")).to_be_visible()
    mapping = page.locator("#importMappingMode")
    mapping_summary = page.locator("#importAdvanced > summary")
    if not mapping_summary.evaluate("(node) => node.parentElement.open"):
        mapping_summary.click()
    expect(mapping).to_be_visible()
    mapping.select_option("manual")
    expect(page.locator("#importManualWrap")).to_be_visible()
    page.locator("#addImportMapping").click()
    expect(
        page.locator("#importColumnMappings").get_by_role(
            "button", name="Удалить набор", exact=True
        )
    ).to_have_count(2)
    page.locator("#importColumnMappings").get_by_role(
        "button", name="Удалить набор", exact=True
    ).last.click()
    expect(
        page.locator("#importColumnMappings").get_by_role(
            "button", name="Удалить набор", exact=True
        )
    ).to_have_count(1)
    mapping.select_option("auto")
    expect(page.locator("#importManualWrap")).not_to_be_visible()
    shared_names.press("Space")
    expect(shared_names).to_have_attribute("aria-pressed", "true")
    expect(page.locator("#dailyWideOptions")).to_be_visible()
    year_trigger = page.locator("#dailyYear + .ref-calendar-field")
    ui.calendar(year_trigger, "05-wide-year", "years")
    repeated_names.click()
    for kind in ("week", "month", "day"):
        page.locator("#importType").select_option(kind)
        expect(repeated_names).to_have_attribute("aria-pressed", "true")
    date_trigger = page.locator("#importWeek + .ref-calendar-field")
    ui.calendar(date_trigger, "06-import-day", "days")


def _check_calendar_loading(ui, report_year):
    page = ui.page
    grid = page.locator("#reportCalendar")
    expect(grid.locator("button[data-month]")).to_have_count(12)
    year = int(report_year.inner_text().split()[0])
    forward = page.locator("#calendarNext")
    forward.focus()
    proof = forward.evaluate("""button => {
                const grid = document.getElementById('reportCalendar');
                const before = grid.getBoundingClientRect().height;
                button.click();
                const shown = parseInt(document.getElementById('referenceReportYear').textContent,10);
                return {before, during: grid.getBoundingClientRect().height,
                        busy: grid.getAttribute('aria-busy'), cards: grid.children.length,
                        shown, inert: grid.inert, months: Array.from(grid.children, n => n.dataset.month),
                        focus: document.activeElement.id, width: innerWidth, height: innerHeight};
            }""")
    assert proof["before"] > 0 and abs(proof["during"] - proof["before"]) <= 1, proof
    assert (proof["cards"], proof["focus"]) == (12, "calendarNext"), proof
    # On a cold read the previous year remains intact but inert. A ready
    # neighbour can replace both the year and all its months in the click.
    assert (proof["busy"], proof["inert"], proof["shown"]) in (
        ("true", True, year),
        ("false", False, year + 1),
    ), proof
    assert proof["months"] == [f'{proof["shown"]:04d}-{m:02d}' for m in range(1, 13)], proof
    expect(grid).to_have_attribute("aria-busy", "false")
    expect(report_year).to_have_text(f"{year + 1} год")
    expect(grid.locator("button[data-month]").first).to_have_attribute(
        "data-month", f"{year + 1:04d}-01"
    )
    page.locator("#calendarPrev").press("Enter")
    expect(grid).to_have_attribute("aria-busy", "false")
    expect(report_year).to_have_text(f"{year} год")
    expect(grid.locator("button[data-month]").first).to_have_attribute(
        "data-month", f"{year:04d}-01"
    )
    (ui.output / "reference-calendar-loading-space.json").write_text(
        json.dumps(proof, indent=2), encoding="utf-8"
    )


def _check_upload(ui):
    page = ui.page
    importer = page.locator("#refImport")
    importer.click()
    ui.panel("upload")
    assert page.evaluate("""() => {
          const bounds = selector => document.querySelector(selector).getBoundingClientRect();
          const status = bounds('#sharedHeader .source-state'), nav = bounds('#sharedHeader .main-nav');
          const tools = bounds('#sharedHeader .head-tools'), upload = bounds('#refImport');
          const settings = bounds('#refSettings');
          return upload.width > 0 && settings.width > 0 && settings.right <= innerWidth &&
            status.right <= upload.left + 1 &&
            (nav.right <= tools.left + 1 || nav.top >= tools.bottom - 1);
        }"""), "Header status, navigation and actions overlap"
    expect(page.locator("#inspectFile")).to_be_disabled()
    expect(page.locator("#saveImport")).to_be_disabled()
    expect(page.locator("#excelFile")).to_be_attached()
    if page.locator("#uploadParameterCard").is_visible():
        _check_import_mapping(ui)
    else:
        expect(page.locator("#uploadStructureExamples")).to_be_visible()
        expect(page.locator("#uploadParameterCard")).to_be_hidden()
        expect(page.locator("#inspectFile")).to_be_hidden()
    ui.record("07-import", page.locator("#toolsPage"))
    check_calendar_position = ui.switch_in_place(
        page.locator("#unifiedUploadCalendar"), keyboard=True
    )
    report_year = page.locator("#referenceReportYear")
    expect(report_year).to_be_visible()
    expect(report_year).not_to_contain_text("загрузка")
    check_calendar_position()
    if ui.has_reports and not ui.screenshot_scope:
        _check_calendar_loading(ui, report_year)
    ui.calendar(report_year, "06-report-calendar-year", "years")
    ui.close_panel(importer)


def _check_empty_tab(ui, target):
    page = ui.page
    empty = page.locator(f'[data-detail-empty="{target}"]')
    expect(empty).to_be_visible()
    expect(empty.locator("h3")).to_have_text(re.compile(r".+"))
    expect(empty.locator("button").first).to_be_enabled()
    if target == "chartPanel":
        expect(page.locator("#chartsContainer")).not_to_be_visible()
        hide_empty = page.get_by_role(
            "switch", name="Скрыть пропуски и нулевые периоды"
        )
        expect(hide_empty).not_to_be_checked()
        hide_empty.press("Space")
        expect(hide_empty).to_be_checked()
        hide_empty.press("Enter")
        expect(hide_empty).not_to_be_checked()
        empty.locator("[data-example-trigger]").click()
        chart_example = page.locator("#chartPanel .detail-example")
        for mode in ("line", "bar", "table"):
            page.locator(
                "#chartPanel .detail-demo-modes [data-mode=" + mode + "]"
            ).click()
            expect(chart_example).to_contain_text("Демонстрационные данные")
        expect(chart_example.locator("tbody tr")).to_have_count(7)
        expect(chart_example.locator("tbody tr").nth(2)).to_contain_text("Нет отчёта")
        expect(chart_example.locator("tbody tr").nth(4)).to_contain_text(
            "Подтверждённый ноль"
        )
        chart_example.get_by_role("button", name="К рабочему экрану →").click()
        expect(empty.locator("[data-example-trigger]")).to_be_focused()


def _check_comparison_modes(ui):
    page = ui.page
    comparison_modes = page.locator("#refComparisonModes")
    comparison_modes.locator('[data-value="organizations"]').click()
    expect(comparison_modes.locator('[data-value="organizations"]')).to_have_attribute(
        "aria-pressed", "true"
    )
    expect(page.locator("#orgComparisonFilters")).to_be_visible()
    ui.record("08-comparison-organizations", page.locator("#comparison"))
    comparison_modes.locator('[data-value="periods"]').click()
    expect(comparison_modes.locator('[data-value="periods"]')).to_have_attribute(
        "aria-pressed", "true"
    )
    local_dates = page.locator("#refComparisonDates")
    if local_dates.count() and local_dates.is_visible():
        if not local_dates.locator("details").evaluate("node => node.open"):
            local_dates.locator("[data-edit-base]").click()
        for index in [0, 1]:
            ui.calendar(
                local_dates.locator(f'[data-compare-date="{index}"]'),
                f"08-comparison-base-{index}",
            )
        local_dates.locator("[data-reset-base]").click()


def _check_chart_table_and_line(
    ui, chart, orientation, spacing, bar_width, chart_height
):
    chart.locator('[data-chart="table"]').click()
    expect(chart.locator('[data-chart="table"]')).to_have_attribute(
        "aria-pressed", "true"
    )
    expect(orientation).to_have_count(0)
    expect(spacing).to_have_count(0)
    expect(bar_width).to_have_count(0)
    expect(chart_height).to_have_count(0)
    line = chart.locator("[data-reference-line]")
    if line.is_visible() and line.is_enabled():
        line.click()
        expect(line).to_have_attribute("aria-pressed", "true")
        expect(orientation).to_have_count(0)
        if ui.has_reports:
            expect(spacing).to_be_visible()
            spacing.press("End")
            expect(spacing).to_have_attribute("aria-valuetext", "176 px")
            spacing.press("Home")
            expect(spacing).to_have_attribute("aria-valuetext", "24 px")
            chart_height.press("End")
            expect(chart_height).to_have_attribute("aria-valuetext", "640 px")
            chart_height.press("Home")
            expect(chart_height).to_have_attribute("aria-valuetext", "230 px")
        else:
            expect(spacing).to_have_count(0)
            expect(chart_height).to_have_count(0)
    else:
        # One selected period cannot show a time-series line.
        expect(line).to_be_visible()
        expect(line).to_be_disabled()
        expect(chart.locator("#chartSinglePeriodHint")).to_be_visible()
        chart.locator('[data-chart="bar"]').click()
        expect(chart.locator('[data-chart="bar"]')).to_have_attribute(
            "aria-pressed", "true"
        )
        if ui.has_reports:
            expect(orientation).to_be_visible()
        else:
            expect(orientation).to_have_count(0)


def _check_chart_controls(ui):
    page = ui.page
    chart = page.locator("#chartPanel")
    settings = chart.locator(".detail-settings")
    orientation = chart.get_by_role("group", name="Расположение столбцов")
    grouping = chart.get_by_role("group", name="Шаг периода")
    spacing = chart.get_by_role("slider", name="Расстояние между отметками")
    bar_width = chart.get_by_role("slider", name="Ширина столбцов")
    chart_height = chart.get_by_role("slider", name="Высота графика")
    expect(grouping).to_be_visible()
    if grouping.is_enabled():
        expect(grouping.get_by_role("button", name="По типу отчёта")).to_have_count(0)
    else:
        expect(grouping.get_by_role("button", name="День", exact=True)).to_have_count(0)
    chart.locator('[data-chart="bar"]').click()
    expect(chart.locator('[data-chart="bar"]')).to_have_attribute(
        "aria-pressed", "true"
    )
    if ui.has_reports:
        expect(orientation).to_be_visible()
        expect(chart_height).to_be_visible()
        if orientation.is_enabled():
            expect(bar_width).to_be_visible()
            orientation.get_by_role("button", name="Горизонтально").click()
            bar_width.press("End")
            expect(bar_width).to_have_attribute("aria-valuetext", "48 px")
        else:
            expect(chart.locator("#chartOrientationHint")).to_be_visible()
    else:
        expect(orientation).to_have_count(0)
        expect(chart_height).to_have_count(0)
        expect(bar_width).to_have_count(0)
    ui.record("08-horizontal-chart", chart)
    if ui.has_reports:
        ui.inventory.append(
            {"step": "08-dynamics-scroll", **check_dynamics_scroll(page)}
        )
        ui.inventory.append(
            {
                "step": "08-dense-vertical-bars",
                **check_dense_vertical_bars(page),
            }
        )
        ui.inventory.append(
            {
                "step": "08-dense-chart-interaction",
                **check_dense_chart_interaction(page),
            }
        )
        if not ui.screenshot_scope:
            ui.inventory.append(
                {
                    "step": "08-compact-line-performance",
                    **measure_compact_lines(page),
                }
            )
    ui.chart_hover(chart)
    if ui.has_reports and orientation.is_enabled():
        orientation.get_by_role("button", name="Вертикально").click()
    _check_chart_table_and_line(
        ui, chart, orientation, spacing, bar_width, chart_height
    )
    assert settings.evaluate("node => node.scrollWidth <= node.clientWidth + 2"), (
        settings.bounding_box()
    )


def _check_analytics_help(ui, target):
    page = ui.page
    ui.record("08-analytics-" + target, page.locator("#toolsPage"))
    help_tables = {
        "usualPanel": "#usualResults .metric-table",
        "regularityPanel": "#regularityResults .metric-table",
    }
    if target == "structurePanel":
        expect(page.locator("#structurePanel")).to_have_js_property(
            "tagName", "SECTION"
        )
        expect(page.locator("#structurePanel > h2")).to_contain_text(
            "Состав работ и доли"
        )
        guide = page.locator("#structureResults .structure-table-help").first
        if guide.is_visible():
            guide.locator("summary").click()
            expect(guide.locator("p")).to_contain_text("процентных пунктах")
            guide.locator("summary").click()
    if target in help_tables:
        ui.table_help(
            help_tables[target],
            "08-" + target + "-table-help",
            expected_count=2 if target == "usualPanel" else 3,
        )
        if target == "usualPanel" and ui.has_reports:
            expect(page.locator("#usualMetrics").get_by_role("checkbox")).to_have_count(
                3
            )
            hints = page.locator("#usualResults .metric-table:visible").first.locator(
                "thead .table-help-button"
            )
            expect(hints.nth(0)).to_have_attribute(
                "aria-label", "Пояснение: Среднее раньше"
            )
            expect(hints.nth(1)).to_have_attribute("aria-label", "Пояснение: Оценка")
    if target == "comparison" and ui.has_reports:
        contribution = page.locator("#contributions")
        expect(contribution.locator(":scope > h3")).to_be_visible(timeout=TIMEOUT)
        expect(contribution).to_have_js_property("tagName", "SECTION")
        expect(contribution.locator(":scope > summary")).to_have_count(0)
        ui.table_help(
            "#contributionResults .metric-table",
            "08-contributions-table-help",
            2,
        )


def _check_department_plot(ui, plot, mode, step):
    page = ui.page
    results = plot.evaluate(
        """(root, mode) => {
                                const svg=root.querySelector('svg[role=img]'), legend=root.querySelector('.chart-legend');
                                if (!svg || !legend) return {unavailable:root.innerText};
                                const plot=svg.parentElement, pager=root.querySelector('[data-sql-scroll-host="chart-periods"]');
                                const marks=[...svg.querySelectorAll('[data-chart-tooltip]')];
                                const labels=[...legend.querySelectorAll('[role=listitem]')];
                                const matches=marks.every(mark => {
                                    const item=labels.find(entry=>mark.dataset.chartTooltip.startsWith(entry.textContent+' · '));
                                    if(!item || mark.getAttribute('aria-label')!==mark.dataset.chartTooltip)return false;
                                    const sample=item.querySelector(mode==='bar'?'rect':'circle,polygon');
                                    return sample?.tagName===mark.tagName && sample.getAttribute('fill')===mark.getAttribute('fill') &&
                                      (mode==='bar'||sample.tagName!=='polygon'||sample.points.length===mark.points.length);
                                });
                                return {marks:marks.length,labels:labels.length,matches,
                                  keyboardStops:plot.tabIndex===0 && marks.length>0 && marks.every(mark=>mark.tabIndex===-1),
                                  isolatedScroll:plot!==root && getComputedStyle(plot).overflowX==='auto' &&
                                    Boolean(plot.compareDocumentPosition(legend)&Node.DOCUMENT_POSITION_FOLLOWING) &&
                                    (!pager || Boolean(pager.compareDocumentPosition(legend)&Node.DOCUMENT_POSITION_FOLLOWING)),
                                  scroll:root.scrollHeight-root.clientHeight,legendScroll:legend.scrollHeight-legend.clientHeight};
                            }""",
        mode,
    )
    if "unavailable" not in results:
        assert results["matches"] and results["labels"] >= 2, results
        assert results["isolatedScroll"], results
        assert results["scroll"] <= 1 and results["legendScroll"] <= 1, results
        assert results["keyboardStops"], results
        region = plot.locator(".chart-plot-scroll,.horizontal-bar-scroll")
        marks = region.locator("svg[role=img] [data-chart-tooltip]")
        region.focus()
        ui.focused(region)
        page.keyboard.press("ArrowRight")
        ui.focused(marks.first)
        page.keyboard.press("End")
        ui.focused(marks.last)
        page.keyboard.press("Home")
        ui.focused(marks.first)
    ui.inventory.append({"step": step + "-geometry", **results})


def _check_combined_charts(ui):
    page = ui.page
    layout = page.locator("#chartSeriesLayoutLabel")
    original_layout = page.locator("#chartSeriesLayout").input_value()
    chart = page.locator("#chartPanel")
    layout.locator('button[value="combined"]').click()
    modes = [("bar", "vertical"), ("bar", "horizontal")]
    if chart.locator("[data-reference-line]").is_enabled():
        modes.insert(0, ("line", None))
    else:
        expect(chart.locator("[data-reference-line]")).to_be_disabled()
    for mode, direction in modes:
        chart.locator(
            "[data-reference-line]" if mode == "line" else '[data-chart="bar"]'
        ).click()
        if direction:
            page.locator(f'#chartOrientationLabel button[value="{direction}"]').click()
        step = "08-department-combined-" + (direction or mode)
        ui.record(step, chart)
        plot = chart.locator(".metric-plot").first
        if not plot.count():
            ui.inventory.append(
                {
                    "step": step,
                    "unavailable": chart.locator("#chartsContainer").inner_text(),
                }
            )
            continue
        _check_department_plot(ui, plot, mode, step)
    page.locator('#chartOrientationLabel button[value="vertical"]').click()
    if chart.locator("[data-reference-line]").is_enabled():
        chart.locator("[data-reference-line]").click()
    else:
        chart.locator('[data-chart="bar"]').click()
    layout.locator(f'button[value="{original_layout}"]').click()


def _check_department_breakdown(ui):
    page = ui.page
    breakdown = page.locator("#chartBreakdownLabel")
    previous_breakdown = page.locator("#chartBreakdown").input_value()
    if breakdown.is_visible() and breakdown.is_enabled():
        breakdown.get_by_role("button", name="Подразделения").click()
        if ui.has_reports:
            saved_size = page.evaluate("({width:innerWidth,height:innerHeight})")
            try:
                for width in (320, 390, 720, 1028):
                    page.set_viewport_size({"width": width, "height": 749})
                    check_shell_layout(page, chart=True)
                    ui.record(
                        f"08-chart-controls-{width}",
                        page.locator("#chartPanel .detail-settings"),
                    )
            finally:
                page.set_viewport_size(saved_size)
        if ui.has_reports and page.locator("#chartSeriesLayoutLabel").is_visible():
            _check_combined_charts(ui)
        ui.record("08-department-totals", page.locator("#toolsPage"))
    ui.table_help(
        "#chartOrgTotals .metric-table",
        "08-department-totals-table-help",
        1,
    )
    if page.locator("#chartBreakdown").input_value() != previous_breakdown:
        breakdown.locator(f'button[value="{previous_breakdown}"]').click()


def _check_analytics_tab(ui, target):
    page = ui.page
    if not ui.has_reports:
        _check_empty_tab(ui, target)
    local_calendars = page.locator("#" + target).locator(
        ".ref-calendar-field:visible:enabled, [data-compare-date]:visible:enabled"
    )
    for index in range(local_calendars.count()):
        ui.calendar(local_calendars.nth(index), f"08-{target}-calendar-{index}")
    if target == "comparison":
        _check_comparison_modes(ui)
    if target == "chartPanel":
        _check_chart_controls(ui)
    if target == "usualPanel" and ui.has_reports:
        work = page.locator("#usualResults .service-link").first
        expect(work).to_be_visible(timeout=TIMEOUT)
        ui.history_close(
            work,
            "analyticsDetails",
            "analyticsDetailContent",
            "closeAnalyticsDetails",
            "08-analytics-work-history",
        )
        expect(page.locator("#toolsPage")).to_be_visible()
    _check_analytics_help(ui, target)
    if target == "chartPanel":
        _check_department_breakdown(ui)
    # Closing/reopening a result disclosure reruns SQL and replaces its
    # table. Check heading controls before exercising that lifecycle.
    ui.check_disclosures(page.locator("#toolsPage"), "08-analytics-disclosures")


def _check_analytics_tabs(ui):
    page = ui.page
    # Tabs must switch actual native sections, not another application route.
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    ui.panel("chartPanel")
    expect(page.locator("#s1")).to_be_visible()
    expect(page.locator("#advancedAnalytics")).to_have_js_property("open", True)
    expect(
        page.get_by_role("heading", name="Подробная аналитика", level=2)
    ).to_be_visible()
    assert page.locator("#toolsPage").evaluate("""el =>
            el.getBoundingClientRect().top >= document.querySelector('#s1').getBoundingClientRect().bottom - 1
        """)
    sections = [
        ("Состав работ", "structurePanel"),
        ("Сравнение", "comparison"),
        ("Отклонения", "usualPanel"),
        ("Частота", "regularityPanel"),
        ("Динамика", "chartPanel"),
    ]
    assert page.locator("#analyticsTabs button").count() == 5
    for title, target in sections:
        check_position = ui.switch_in_place(
            page.locator("#analyticsTabs").get_by_role(
                "button", name=title, exact=True
            ),
            keyboard=target == "comparison",
        )
        ui.panel(target)
        check_position()
        expect(page.locator("#" + target + " .detail-date-scope")).to_have_count(1)
        _check_analytics_tab(ui, target)
    chart_tab = page.locator('#analyticsTabs [data-section="chartPanel"]')
    chart_tab.focus()
    ui.focused(chart_tab)
    ui.panel("chartPanel")
    page.keyboard.press("Escape")
    ui.panel("chartPanel")
    ui.focused(chart_tab)


def _check_adjacent_history(ui):
    page = ui.page
    # No duplicate summary in the detail tabs. Adjacent-period history
    # is available directly from the primary Changes screen.
    page.locator("#sharedHeader .main-nav button").nth(1).click()
    expect(page.locator("#s2")).to_be_visible()
    history_button = page.locator("#referenceAdjacentHistory")
    expect(history_button).to_be_visible()
    history_button.click()
    ui.panel("changes")
    expect(page.locator("#toolsPage .tool-tabs")).to_be_hidden()
    latest = page.evaluate("""() => window.desktopAPI.unifiedPeriodOptions(
              window.unifiedUI.revision, 'day', null, null, 1)""")["max"]
    assert latest, "The real daily import must provide a latest report date"
    common_period(page, "День", latest)
    expect(page.locator("#changesToCalendar")).to_be_hidden()
    expect(page.locator("#changes .detail-date-scope")).to_contain_text(
        ".".join(latest.split("-")[::-1])
    )
    more = page.locator("#changesMoreOptions")
    if not more.evaluate("(node) => node.open"):
        more.locator(":scope > summary").click()
    if page.locator("#changesSearch").input_value():
        page.locator("#changesSearch").fill("")
    page.locator("#changesMode").select_option("all")
    page.locator("#changesDirection").select_option("all")
    work = page.locator("#changesResults .service-link").first
    expect(work).to_be_visible(timeout=TIMEOUT)
    ui.history_close(
        work,
        "changeDetails",
        "changeDetailContent",
        "closeChangeDetails",
        "09-native-change-history",
    )
    ui.panel("changes")
    ui.record("09-adjacent-history", page.locator("#changes"))
    ui.close_panel(history_button)
    page.locator("#sharedHeader .main-nav button").first.click()


def _check_settings(ui, initial_size, initial_theme):
    page = ui.page
    settings = page.locator("#refSettings")
    settings.click()
    ui.panel("storage")
    expect(page.get_by_role("heading", name="Настройки", level=1)).to_be_focused()
    expect(page.locator("#reportShell")).to_be_hidden()
    expect(page.locator("#s1")).to_be_hidden()
    expect(page.locator("#backBtn")).to_have_text("← К анализу")
    expect(page.locator("#backBtn")).to_have_accessible_name(
        "Вернуться в раздел «Динамика»"
    )
    page.locator('input[name="appearanceThemeChoice"][value="light"]').check()
    page.locator('input[name="appearanceSizeChoice"][value="90"]').check()
    assert page.locator(".placement-setting").evaluate("""setting => {
          const panels = [setting.previousElementSibling, setting];
          const sources = document.querySelector('#reportPartsSettings');
          if (sources?.getClientRects().length) panels.push(sources);
          panels.push(document.querySelector('#organizationFields').parentElement);
          const rects = panels.map(panel => panel.getBoundingClientRect());
          const gaps = rects.slice(1).map((rect, i) => rect.top - rects[i].bottom);
          return rects.every(rect => rect.height > 0) && Math.min(...gaps) > 0
            && Math.max(...gaps) - Math.min(...gaps) <= 2;
        }"""), "Filter placement must have equal gaps above and below"
    update_notes = page.locator("#appUpdateWhatsNew")
    available_notes = bool(
        update_notes.count() and update_notes.is_visible() and update_notes.is_enabled()
    )
    ui.inventory.append(
        {
            "step": "09-update-notes-availability",
            "available": available_notes,
            "reason": None
            if available_notes
            else "No new version notes are offered in this session; installation is not exercised.",
        }
    )
    if available_notes:
        update_notes.click()
        notes_dialog = page.locator("#appUpdateNotes")
        ui.modal(notes_dialog)
        ui.record("09-update-notes", notes_dialog)
        page.locator("#closeUpdateNotes").click()
        expect(notes_dialog).not_to_be_visible()
        ui.focused(update_notes)
        update_notes.click()
        expect(notes_dialog).to_be_visible()
        page.keyboard.press("Escape")
        expect(notes_dialog).not_to_be_visible()
        ui.focused(update_notes)
    ui.record("09-settings-large", page.locator("#storage"))
    page.locator(f'input[name="appearanceSizeChoice"][value="{initial_size}"]').check()
    page.locator(
        f'input[name="appearanceThemeChoice"][value="{initial_theme}"]'
    ).check()
    ui.close_panel(settings, return_panel="chartPanel")
    settings.click()
    ui.panel("storage")
    page.locator('input[name="appearanceThemeChoice"]:checked').focus()
    page.keyboard.press("Escape")
    ui.panel("chartPanel")
    ui.focused(settings)

    if ui.has_reports:
        _check_adjacent_history(ui)
    settings.click()
    ui.panel("storage")
    settings.click()
    expect(page.locator("#s1")).to_be_visible()
    ui.panel("chartPanel")
    ui.focused(settings)


def _check_filter_pickers(ui):
    page = ui.page
    for kind in ["orgs", "works"]:
        picker = page.locator(f'#reportShell [data-pick="{kind}"]')
        before = picker.inner_text()
        picker.click()
        sheet = page.locator("#sheet")
        ui.modal(sheet)
        checkboxes = sheet.locator('input[type="checkbox"]')
        if checkboxes.count():
            if not checkboxes.first.is_enabled():
                sheet.get_by_role("button", name="Снять выбор", exact=True).click()
            checkboxes.first.set_checked(not checkboxes.first.is_checked())
            expect(picker).to_have_text(before)
        ui.record("13-picker-" + kind, sheet)
        ui.close_sheet(picker)
        expect(picker).to_have_text(before)
        picker.click()
        ui.close_sheet(picker, "escape")
        picker.click()
        action = "Готово" if kind == "works" else "Применить"
        page.locator("#sheet").get_by_role("button", name=action, exact=True).click()
        expect(page.locator("#sheet")).not_to_be_visible()
        ui.focused(picker)
        expect(picker).to_have_text(before)


def _check_toolbar_filters(ui):
    page = ui.page
    # Shared date/unit and picker dialogs are tested from the actual toolbar.
    fold = common_filters(page)
    select_filter_period(fold, "День", "range")
    ui.calendar(
        page.locator('#reportShell [data-date="start"]'),
        "10-shared-day",
        "days",
        commit=True,
    )
    for name, mode in [("Неделя", "days"), ("Месяц", "months"), ("Год", "years")]:
        select_filter_period(fold, name, "range")
        ui.calendar(
            page.locator('#reportShell [data-date="start"]'),
            "11-shared-" + mode + "-" + name,
            mode,
        )
    base_start = page.locator("#reportShell [data-base-start]")
    base_end = page.locator("#reportShell [data-base-end]")
    expect(base_start).to_be_visible()
    expect(base_end).to_be_visible()
    expect(base_start).to_have_attribute("aria-haspopup", "dialog")
    expect(base_end).to_have_attribute("aria-haspopup", "dialog")
    ui.calendar(base_start, "12-baseline-start", "years")
    ui.calendar(base_end, "12-baseline-end", "years")
    baseline = page.locator("#sum-base")
    for rule in ("year", "prev"):
        baseline.select_option(rule)
        expect(baseline).to_have_value(rule)
    baseline_before = baseline.input_value()
    baseline.select_option("custom")
    expect(page.locator("dialog.period-calendar[open]")).to_have_count(1)
    page.locator("dialog.period-calendar[open]").get_by_role(
        "button", name="Отмена", exact=True
    ).click()
    expect(baseline).to_have_value(baseline_before)
    ui.focused(baseline)

    _check_filter_pickers(ui)
    page.keyboard.press("Escape")
    assert not fold.evaluate("(node) => node.open")
    reopen_filter = (
        page.locator("#summaryFilters")
        if not fold.is_visible()
        else fold.locator(":scope > summary")
    )
    ui.focused(reopen_filter)
    reopen_filter.click()
    expect(fold).to_have_js_property("open", True)


def _check_change_controls(ui):
    page = ui.page
    # Main tabs, help and sensitivity are ordinary route buttons.
    page.locator("#sharedHeader").get_by_role(
        "button", name="Анализ изменений", exact=True
    ).click()
    expect(page.locator("#s2")).to_be_visible(timeout=TIMEOUT)
    expect(page.locator("#s1")).not_to_be_visible()
    sensitivity = page.locator("#s2").get_by_role("button", name="Порог:", exact=False)
    before = sensitivity.inner_text()
    sensitivity.click()
    sheet = page.locator("#sheet")
    ui.modal(sheet)
    slider = sheet.locator('input[type="range"]')
    slider.focus()
    slider.press("End")
    expect(sensitivity).to_have_text(before)
    ui.record("14-sensitivity-draft", sheet)
    ui.close_sheet(sensitivity)
    expect(sensitivity).to_have_text(before)
    sensitivity.click()
    page.locator("#sheet").get_by_role("button", name="Применить", exact=True).click()
    expect(page.locator("#sheet")).not_to_be_visible()
    ui.focused(sensitivity)
    expect(sensitivity).to_have_text(before)
    help_button = page.locator("#s2").get_by_role(
        "button", name="Как читать результаты?", exact=True
    )
    help_button.click()
    ui.modal(page.locator("#sheet"))
    ui.record("15-changes-help", page.locator("#sheet"))
    ui.close_sheet(help_button, "escape")
    ui.record("16-changes", page.locator("#s2"))
    page.locator("#sharedHeader").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    expect(page.locator("#s1")).to_be_visible()


def _check_themes_and_sticky_headers(ui, initial_theme):
    page = ui.page
    fold = page.locator("#reportShell .filter-fold")
    initially_open = fold.evaluate("el=>el.open")
    if not initially_open:
        common_filters(page)
    try:
        for theme in ("light", "dark"):
            page.locator("#appearanceTheme").select_option(theme, force=True)
            expect(page.locator("#refRoot")).to_have_attribute("data-theme", theme)
            for width in (720, 1028):
                page.set_viewport_size({"width": width, "height": 749})
                page.screenshot(animations="disabled")
                check_shell_layout(page, headings=True)
                check_sticky_table_header(page)
                ui.record(f"17-shell-{theme}-{width}", page.locator("#reportShell"))
                if theme == "light":
                    row = page.locator("#s1 .table-viewport tbody tr").first
                    cell = row.locator("td").first
                    cell.hover()
                    expected = cell.evaluate("""cell => {
                              const probe = document.createElement('span');
                              probe.style.backgroundColor = 'var(--hover)';
                              cell.append(probe);
                              const color = getComputedStyle(probe).backgroundColor;
                              probe.remove();
                              return color;
                            }""")
                    expect(row).to_have_css("background-color", expected)
                fold.locator(":scope > summary").click()
                page.screenshot(animations="disabled")
                check_shell_layout(page, folded=True)
                common_filters(page)
    finally:
        page.locator("#appearanceTheme").select_option(initial_theme, force=True)
        if not initially_open and fold.evaluate("el=>el.open"):
            fold.locator(":scope > summary").click()


def _check_filter_focus(ui):
    page = ui.page
    check_filter_placement(page, ui.record)
    page.evaluate("window.referenceFilters.openFilters()")
    works = page.locator('#reportShell [data-pick="works"]')
    works.click()
    search = page.get_by_role("searchbox", name="Найти работу")
    expect(search).to_be_focused()
    # Compare with the same CSS length rendered at this WebView's pixel scale.
    offset = search.evaluate("""input => {
        const probe = document.createElement('span');
        probe.style.cssText = 'position:absolute;visibility:hidden;outline-offset:-2px';
        input.parentElement.append(probe);
        try { return getComputedStyle(probe).outlineOffset; }
        finally { probe.remove(); }
    }""")
    expect(search).to_have_css("outline-offset", offset)
    page.locator("#sheet").get_by_role("button", name="Закрыть", exact=True).click()
    ui.focused(works)


def _check_responsive_layout(ui, initial_zoom, initial_revision):
    page = ui.page
    # Layout checks include classic Windows scrollbars (clientWidth, not innerWidth).
    for width, height in [
        (1440, 1000),
        (800, 1000),
        (768, 1024),
        (390, 844),
        (320, 568),
    ]:
        page.set_viewport_size({"width": width, "height": height})
        assert page.evaluate(
            "document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
        ), width
        ui.record(f"17-summary-{width}", page.locator("#s1"))
    page.set_viewport_size({"width": 1440, "height": 1000})
    page.locator("html").evaluate('(node) => node.style.zoom = "1.3"')
    assert page.evaluate(
        "document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
    )
    ui.record("18-summary-130-percent", page.locator("#s1"))
    page.locator("html").evaluate(
        "(node, zoom) => node.style.zoom = zoom", initial_zoom
    )
    assert page.evaluate("window.unifiedUI.revision") == initial_revision, (
        "Read-only shell inventory changed storage"
    )


def check_reference(page, output, has_reports, *, screenshot_scope=None):
    output = Path(output)
    output.mkdir(parents=True, exist_ok=True)
    ui = ReferenceShell(page, output, has_reports, screenshot_scope)
    page.wait_for_function(
        """() => window.appReady && Number.isSafeInteger(window.unifiedUI?.revision)
      && window.unifiedUI.snapshot""",
        timeout=TIMEOUT,
    )
    assert page.evaluate("window.appReady") is True
    initial_viewport = page.viewport_size
    initial_window_size = page.evaluate(
        "({width: window.innerWidth, height: window.innerHeight})"
    )
    initial_zoom = page.locator("html").evaluate("(node) => node.style.zoom")
    initial_revision = page.evaluate("window.unifiedUI.revision")
    initial_theme = page.locator("#appearanceTheme").input_value()
    initial_size = page.locator("#appearanceSize").input_value()
    try:
        _check_summary(ui)
        _check_summary_quality(ui)
        _check_management(ui)
        _check_upload(ui)
        _check_analytics_tabs(ui)
        _check_settings(ui, initial_size, initial_theme)
        _check_toolbar_filters(ui)
        _check_change_controls(ui)
        if has_reports:
            _check_themes_and_sticky_headers(ui, initial_theme)
            _check_filter_focus(ui)
        _check_responsive_layout(ui, initial_zoom, initial_revision)
    finally:
        # A failing assertion must not leave zoom/viewport settings for later native tests.
        page.locator("html").evaluate(
            "(node, zoom) => node.style.zoom = zoom", initial_zoom
        )
        restore_viewport(page, initial_viewport, initial_window_size)
