"""Drag the native thumb in the prepared detail view with synthetic IPC."""

from playwright.sync_api import expect


def check_tables(case):
    page = case.page
    page.set_viewport_size({"width": 1320, "height": 900})
    page.locator('.tool-tabs [data-section="chartPanel"]').click()
    settings = page.locator("#chartPanel .detail-settings")
    settings.locator('[data-chart="table"]').click()
    settings.get_by_role("group", name="Показатели", exact=True).get_by_role(
        "checkbox", name="Количество", exact=True
    ).check()
    page.evaluate("""() => {
        const rows=Array.from({length:36},(_,i)=>({
            key:'work:row'+i,name:'Работа '+(i+1),kind:'work'
        }));
        fixture.names.push(...rows);
        return unifiedAnalytics.applyReferenceScope(fixture.scope(7,'2024-01-05','2024-02-28',rows));
    }""")
    tables = page.locator("#dataTable .table-scroll")
    tracks = page.locator("#dataTable .table-horizontal-scroll")
    expect(tables).to_have_count(2)
    expect(tracks).to_have_count(2)
    view, track = tables.first, tracks.first
    expect(view.locator("tbody tr")).to_have_count(37)
    case.assertGreater(view.locator("thead th").count(), 16)
    frames = "() => new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done())))"
    page.evaluate(frames)
    # The independent folder watcher polls every three seconds even on an idle screen.
    page.evaluate("""() => {
        const invoke=__TAURI__.core.invoke.bind(__TAURI__.core);
        window.scrollReads=[];
        __TAURI__.core.invoke=(name,args)=>{
            if(name!=='list_excel'||args?.background!==true)scrollReads.push(name);
            return invoke(name,args);
        };
    }""")

    def position():
        page.evaluate(frames)
        x, thumb = view.evaluate("v=>[v.scrollLeft,v.previousElementSibling.scrollLeft]")
        case.assertLessEqual(abs(x - thumb) * zoom, 1.5)
        return x

    for zoom in (1, 0.9):
        with case.subTest(zoom=zoom):
            page.evaluate("v=>document.documentElement.style.zoom=v", zoom)
            page.evaluate(frames)
            view.evaluate("""v=>{
                v.scrollTo(0,0);
                v.scrollIntoView({block:'center'});
            }""")
            page.evaluate(frames)
            for table in tables.all():
                # One sticky X control, no native duplicate below the table.
                duplicate = table.evaluate("""v=>{
                    const css=getComputedStyle(v);
                    return v.offsetHeight-v.clientHeight-
                        parseFloat(css.borderTopWidth)-parseFloat(css.borderBottomWidth);
                }""")
                case.assertLessEqual(duplicate, 1)
            expect(track).to_be_visible()
            box = track.bounding_box()
            first = view.locator("tbody td").first
            pinned = first.bounding_box()["x"]
            x, y = box["x"] + 52, box["y"] + box["height"] / 2
            page.mouse.move(x, y)
            page.mouse.down()
            try:
                last = position()
                case.assertEqual(last, 0)
                for offset in (35, 80, 126, 170, 220, 265, 318):
                    page.mouse.move(x + offset, y)
                    now = position()
                    case.assertGreater(now, last)
                    last = now
                for offset in (270, 220, 170, 110):
                    page.mouse.move(x + offset, y)
                    now = position()
                    case.assertLess(now, last)
                    last = now
                page.mouse.move(x + box["width"] - 60, y)
                end = position()
                case.assertGreater(end, last)
            finally:
                page.mouse.up()
            case.assertEqual(position(), end)
            case.assertEqual(position(), end)
            case.assertAlmostEqual(first.bounding_box()["x"], pinned, delta=1)
            case.assertLessEqual(
                view.evaluate("v=>v.scrollWidth-v.clientWidth-v.scrollLeft"), 1.5
            )
            view.evaluate("v=>v.scrollLeft=300")
            case.assertAlmostEqual(position(), 300, delta=1)
            page.set_viewport_size({"width": 1250, "height": 900})
            case.assertAlmostEqual(position(), 300, delta=1)
            page.set_viewport_size({"width": 1320, "height": 900})
            case.assertAlmostEqual(position(), 300, delta=1)
            view.evaluate("v=>v.scrollLeft=0")
            case.assertEqual(position(), 0)
            page.evaluate("""() => {
                window.keyDone=false;
                document.querySelector('#dataTable .table-horizontal-scroll')
                    .addEventListener('scrollend',()=>window.keyDone=true,{once:true});
            }""")
            track.press("ArrowRight")
            page.wait_for_function("window.keyDone")
            page.wait_for_function("document.querySelector('#dataTable .table-scroll').scrollLeft>0")
            view.hover()
            view.evaluate("""v=>{
                window.wheelDone=false;
                v.addEventListener('scrollend',()=>window.wheelDone=true,{once:true});
            }""")
            page.mouse.wheel(150, 0)
            page.wait_for_function("window.wheelDone")
            page.wait_for_function("document.querySelector('#dataTable .table-scroll').scrollLeft>100")
            header = view.locator("thead")
            top = header.bounding_box()["y"]
            view.evaluate("v=>v.scrollTop=180")
            position()
            case.assertGreater(view.evaluate("v=>v.scrollTop"), 150)
            case.assertAlmostEqual(header.bounding_box()["y"], top, delta=1)
    case.assertEqual(page.evaluate("scrollReads"), [])
