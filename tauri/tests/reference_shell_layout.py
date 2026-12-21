"""Visual acceptance measurements shared by Chromium and the installed WebView2."""

import re

from playwright.sync_api import expect

SHELL_METRICS = """() => {
  const rect = el => el.getBoundingClientRect(), visible = el => el && rect(el).width && rect(el).height;
  const luminance = color => {
    const rgb=color.match(/[\\d.]+/g).slice(0,3).map(n=>Number(n)/255)
      .map(v=>v<=.04045?v/12.92:((v+.055)/1.055)**2.4);
    return .2126*rgb[0]+.7152*rgb[1]+.0722*rgb[2];
  };
  const ratio = (el, pseudo) => {
    let node=el;
    while(node){
      const background=getComputedStyle(node).backgroundColor;
      if(background!=='transparent' && background!=='rgba(0, 0, 0, 0)'){
        const a=luminance(background),b=luminance(getComputedStyle(el,pseudo).color);
        return (Math.max(a,b)+.05)/(Math.min(a,b)+.05);
      }node=node.parentElement;
    }
    throw Error('No opaque theme background for '+el.textContent);
  };
  const fields=[...document.querySelectorAll('#chartPanel fieldset[data-chart-choice]')].filter(visible).map(el=>{
    const buttons=[...el.querySelectorAll('button')].filter(visible);
    return {id:el.id,selected:buttons.filter(button=>button.getAttribute('aria-pressed')==='true').length,
      fits:buttons.every(button=>button.scrollWidth<=button.clientWidth+1 && button.scrollHeight<=button.clientHeight+1)};
  });
  const headings=[...document.querySelectorAll('#reportShell .filter-fold > summary strong,#reportShell .date-group-title')].filter(visible)
    .map(el=>({title:el.textContent.trim(),ratio:ratio(el)}));
  const comparisonCaption=document.querySelector('#reportShell .filter-summary');
  const captionSelector=visible(comparisonCaption)?'#reportShell :is(.filter-current-period,.filter-summary)':
    '#s1 :is(.compact-report-range,#summaryFilters)';
  const captions=[...document.querySelectorAll(captionSelector)].filter(visible)
    .map(el=>({text:el.textContent.trim(),ratio:ratio(el)}));
  const filterText=[...document.querySelectorAll('#reportShell .lbl, #reportShell .filter-shortcuts :is(.chip,.filter-reset):enabled')].filter(visible)
    .map(el=>({text:el.textContent.trim(),ratio:ratio(el)}));
  const actions=document.querySelector('#s1 .summary-bottom-actions'),main=actions?.parentElement;
  let summaryGaps=null;
  if(visible(actions) && visible(main) && visible(actions.previousElementSibling)){
    summaryGaps=[rect(actions).top-rect(actions.previousElementSibling).bottom,rect(main).bottom-rect(actions).bottom];
  }
  return {width:innerWidth,headings,captions,fields,filterText,summaryGaps,comparisonCaptionVisible:visible(comparisonCaption)};
}"""


def check_shell_layout(page, *, headings=False, chart=False, folded=False):
    """Called after theme/layout transitions have settled."""
    metrics = page.evaluate(SHELL_METRICS)
    if headings:
        assert len(metrics["headings"]) == 3, metrics
        assert all(h["ratio"] >= 4.5 for h in metrics["headings"]), metrics
        assert metrics["filterText"] and all(
            item["ratio"] >= 4.5 for item in metrics["filterText"]
        ), metrics
        gaps = metrics["summaryGaps"]
        if gaps is not None:
            assert gaps[0] > 0 and abs(gaps[0] - gaps[1]) <= 2, metrics
    if headings:
        assert not metrics["comparisonCaptionVisible"], metrics
    if folded:
        assert len(metrics["captions"]) == 2, metrics
        assert all(part["ratio"] >= 4.5 for part in metrics["captions"]), metrics
    if chart:
        assert metrics["fields"], metrics
        assert all(f["fits"] and f["selected"] == 1 for f in metrics["fields"]), metrics
    return metrics


def check_filter_button_text(buttons):
    failures = []
    for button in buttons:
        measured = button.evaluate("""button => {
            const range = document.createRange();
            range.selectNodeContents(button);
            const rect = button.getBoundingClientRect();
            const lines = [...range.getClientRects()];
            return {label: button.textContent, button: rect.toJSON(), lines: lines.map(r => r.toJSON()),
                contained: lines.every(r => r.left >= rect.left - 0.5 && r.right <= rect.right + 0.5 &&
                    r.top >= rect.top - 0.5 && r.bottom <= rect.bottom + 0.5)};
        }""")
        if not measured["lines"] or not measured["contained"]:
            failures.append(measured)
    assert not failures, failures


def check_sidebar_shift_labels(page):
    """The entire visible label, including its arrow, must remain in the button."""
    group = page.locator("#refRoot[data-filter-sidebar] #reportShell .date-shifts")
    expect(group).to_be_visible()
    buttons = group.get_by_role("button")
    expect(buttons).to_have_count(2)
    for button in buttons.all():
        expect(button).to_be_enabled()
    check_filter_button_text(buttons.all())
    assert group.evaluate("""group => [group, group.closest('.filter-content')].every(
        el => el.scrollWidth <= el.clientWidth + 1)""")


def check_sidebar_date_labels(page):
    content = page.locator("#refRoot[data-filter-sidebar] #reportShell .filter-content")
    expect(content).to_be_visible()
    dates = content.locator(".report-dates .date-field-trigger:visible")
    expect(dates).to_have_text([re.compile(r"^\d{2}\.\d{2}\.\d{4}$")] * 4)
    apply = content.get_by_role("button", name="Применить", exact=True)
    reset = content.get_by_role("button", name="Сбросить", exact=True)
    expect(apply).to_be_visible()
    expect(reset).to_be_visible()
    check_filter_button_text([*dates.all(), apply, reset])
    assert content.evaluate("el => el.scrollWidth <= el.clientWidth + 1")


def check_widescreen_margins(page):
    """At standard scale the old side margins included 32 px of page padding."""
    layout = page.evaluate("""() => {
      const rect = selector => document.querySelector(selector).getBoundingClientRect();
      const root = rect('#refRoot'), report = rect('#s1 main'), filters = rect('#reportShell > .report-filter');
      return {viewport:innerWidth, width:root.width, report:[report.left-root.left,root.right-report.right],
              filters:[filters.left-root.left,root.right-filters.right], overflow:document.documentElement.scrollWidth};
    }""")
    limit = 2000 if layout["viewport"] <= 2000 else 1720
    old_edge = max(0, layout["width"] - limit) / 2
    # The header and left gutter keep the old two-thirds rule. Only the
    # right work area gains 22 CSS pixels at desktop widths.
    for side, extra in enumerate((0, 22)):
        assert abs(layout["report"][side] - old_edge / 1.5 - extra) <= 1, layout
        assert abs(layout["filters"][side] - (old_edge + 32) / 1.5 - extra) <= 1, layout
    assert layout["overflow"] <= layout["viewport"], layout


def _check_report_frame(page, *, with_rail):
    """Pinning the filter moves the navigation from the rail into the header."""
    root = page.locator("#refRoot").bounding_box()
    rail = page.locator("#desktopNavigation").bounding_box()
    report = page.locator("#s1 main").bounding_box()
    header = page.locator("#sharedHeader").bounding_box()
    brand = page.locator("#sharedHeader .brand").bounding_box()
    title = page.locator("#s1 .title-row").bounding_box()
    assert (rail is not None) == with_rail, rail
    left = rail["width"] if with_rail else 0
    assert abs(root["x"] - left) <= 2, root
    assert abs(header["x"] - root["x"]) <= 2, header
    assert abs(header["width"] - root["width"]) <= 2, header
    scale = page.locator("#s1").evaluate("el => el.currentCSSZoom")
    center = root["x"] + (root["width"] - 22 * scale) / 2
    assert abs(report["x"] + report["width"] / 2 - center) <= 2, report
    assert abs(brand["x"] - title["x"]) <= 2, (brand, title)
    return report["width"]


# Like the other CDP geometry checks, wait for layout directly. Chromium's
# wait_for_function polling can require page-side eval, disallowed by Tauri.
_LAYOUT_FRAME = "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"


class _FilterLayout:
    def __init__(self, page, record):
        self.page = page
        self.record = record
        self.placement = page.locator("#appearanceFilterPlacement")
        size = page.locator("#appearanceSize")
        self.fold = page.locator("#reportShell .filter-fold")
        self.trigger = self.fold.locator(":scope > summary")
        self.previous_size, self.previous_placement = (
            size.input_value(),
            ("side" if self.placement.is_checked() else "top"),
        )
        self.previous_open = self.fold.evaluate("el => el.open")
        self.content = self.fold.locator(".filter-content")
        self.sidebar = page.locator("#reportShell")
        self.settings = page.locator("#storage")
        self.settings_already_open = self.settings.is_visible()
        self.settings_button = page.locator("#refSettings")
        self.back = page.locator("#backBtn")

    def appearance(self, *, mode=None, scale=None):
        page = self.page
        if not self.settings.is_visible():
            self.settings_button.click()
        expect(self.settings).to_be_visible()
        expect(self.sidebar).to_be_hidden()
        if scale is not None:
            choice = page.locator(
                f'input[name="appearanceSizeChoice"][value="{scale}"]'
            )
            choice.focus()
            choice.check()
            expect(choice).to_be_focused()
            expect(page.locator("#refRoot")).to_have_attribute("data-ui-size", scale)
        if mode is not None:
            self.placement.set_checked(mode == "side")
        self.back.click()
        expect(self.settings).to_be_hidden()
        expect(page.locator("#s1")).to_be_visible()
        page.evaluate(_LAYOUT_FRAME)

    def check_top(self):
        page = self.page
        page.set_viewport_size({"width": 1920, "height": 1080})
        self.appearance(mode="top", scale="standard")
        check_widescreen_margins(page)
        page.set_viewport_size({"width": 2560, "height": 1440})
        page.evaluate(_LAYOUT_FRAME)
        check_widescreen_margins(page)
        page.set_viewport_size({"width": 1440, "height": 650})
        self.appearance(mode="top")
        # Leave the initially expanded controls in the document and scroll
        # past them, just as someone reading the summary with the mouse would.
        page.evaluate("window.scrollTo(0,0)")
        if not self.fold.evaluate("el => el.open"):
            self.trigger.click()
        page.locator("#sharedHeader .main-nav button").first.focus()
        assert self.sidebar.evaluate("el => getComputedStyle(el).position") == "sticky"
        page.evaluate(
            "window.scrollTo(0,Math.min(560,document.documentElement.scrollHeight-innerHeight))"
        )
        page.evaluate(_LAYOUT_FRAME)
        expect(self.fold).to_have_js_property("open", True)
        assert (
            abs(
                self.sidebar.bounding_box()["y"]
                - page.locator("#sharedHeader").bounding_box()["height"]
            )
            <= 2
        )
        y = page.evaluate("scrollY")
        assert y > 150
        self.trigger.press("Enter")
        expect(self.fold).to_have_js_property("open", False)
        self.trigger.press("Enter")
        expect(self.fold).to_have_js_property("open", True)
        page.evaluate(_LAYOUT_FRAME)
        assert abs(page.evaluate("scrollY") - y) <= 2
        report_body = self.content.bounding_box()
        assert 0 <= report_body["y"] < 160, report_body
        assert (report_body["y"] + report_body["height"]) <= 650, report_body
        self.record("18-filter-top-open", self.fold, scroll=False)
        self.trigger.press("Escape")
        assert not self.fold.evaluate("el => el.open")
        assert abs(page.evaluate("scrollY") - y) <= 2

    def check_sidebar_position(self, scale, header):
        page = self.page
        origin = self.sidebar.bounding_box()["y"]
        # Measure against the real scroll position; a short document cannot
        # scroll past its available content even when a larger Y is requested.
        page.evaluate(
            "y => scrollTo({top:y,behavior:'instant'})", max(560, origin + 40)
        )
        page.evaluate(_LAYOUT_FRAME)
        scrolled_y = page.evaluate("scrollY")
        expected_top = max(header.bounding_box()["height"], origin - scrolled_y)
        assert abs(header.bounding_box()["y"]) <= 2
        sidebar_box = self.fold.bounding_box()
        report_box = page.locator("#s1 .title-row").bounding_box()
        assert abs(self.sidebar.bounding_box()["y"] - expected_top) <= 2, (
            scale,
            origin,
            scrolled_y,
            expected_top,
        )
        inset = self.fold.evaluate("""el => {
              const panel = el.closest('.report-filter');
              return parseFloat(getComputedStyle(panel).insetBlockStart) * panel.currentCSSZoom;
            }""")
        assert abs(sidebar_box["y"] - expected_top - inset) <= 2, (
            scale,
            expected_top,
            inset,
            sidebar_box,
        )
        assert sidebar_box["x"] + sidebar_box["width"] <= report_box["x"] + 2, (
            scale,
            sidebar_box,
            report_box,
        )
        assert scrolled_y > origin + 2, (
            "Analytics should scroll past the header",
            scale,
            origin,
            scrolled_y,
        )
        if scale == "standard":
            self.record("18-filter-side", self.fold, scroll=False)
        return scrolled_y

    def check_reset_focus(self, scale, scrolled_y, reset):
        page = self.page
        # A preserved draft enables Apply after Reset. Find the actual
        # predecessor of Reset and traverse that boundary with the keyboard.
        controls = self.content.locator("button:enabled:visible")
        index = controls.evaluate_all(
            "nodes=>nodes.findIndex(n=>n.matches('.filter-reset'))"
        )
        assert index > 0, (scale, index)
        previous_button = controls.nth(index - 1)
        previous_button.focus()
        expect(previous_button).to_be_focused()
        page.keyboard.press("Tab")
        expect(reset).to_be_focused()
        page.evaluate(_LAYOUT_FRAME)
        bounds = reset.bounding_box()
        body = self.content.bounding_box()
        visible_bottom = min(page.evaluate("innerHeight"), body["y"] + body["height"])
        assert (
            bounds["y"] >= body["y"] - 2
            and bounds["y"] + bounds["height"] <= visible_bottom + 2
        ), (
            scale,
            bounds,
            body,
            visible_bottom,
            self.content.evaluate(
                "el => ({scrollTop:el.scrollTop,scrollHeight:el.scrollHeight,clientHeight:el.clientHeight})"
            ),
        )
        apply = self.content.locator("[data-apply-filters]")
        if apply.is_enabled():
            page.keyboard.press("Tab")
            expect(apply).to_be_focused()
            page.keyboard.press("Shift+Tab")
            expect(reset).to_be_focused()
            page.evaluate(_LAYOUT_FRAME)
        assert abs(page.evaluate("scrollY") - scrolled_y) <= 2, (
            scale,
            scrolled_y,
            page.evaluate("scrollY"),
        )
        assert page.evaluate(
            "document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
        )

    def check_scales(self):
        page = self.page
        reset = self.fold.locator(".filter-reset")
        for scale in ("80", "90", "standard"):
            # At 80%, the compact report needs a shorter window to exercise pinning.
            page.set_viewport_size(
                {"width": 2600, "height": 560 if scale == "80" else 650}
            )
            self.appearance(mode="top", scale=scale)
            page.evaluate("scrollTo({top:0,behavior:'instant'})")
            header = page.locator("#sharedHeader")
            page.evaluate(_LAYOUT_FRAME)
            original_width = _check_report_frame(page, with_rail=True)
            self.appearance(mode="side")
            expect(self.sidebar).to_have_css("--filter-at-side", "1")
            page.evaluate(_LAYOUT_FRAME)
            width = _check_report_frame(page, with_rail=False)
            assert abs(width - original_width) <= 2, (scale, original_width, width)
            scrolled_y = self.check_sidebar_position(scale, header)
            self.check_reset_focus(scale, scrolled_y, reset)

    def check_themes(self):
        page = self.page
        page.set_viewport_size({"width": 2160, "height": 650})
        self.appearance(scale="standard")
        expect(self.sidebar).to_have_css("--filter-at-side", "1")
        side_box = self.fold.bounding_box()
        report_box = page.locator("#s1 .title-row").bounding_box()
        assert side_box["x"] + side_box["width"] <= report_box["x"] + 2, (
            side_box,
            report_box,
        )
        theme = page.locator("#appearanceTheme")
        initial_theme = theme.input_value()
        try:
            for color in ("light", "dark"):
                theme.select_option(color, force=True)
                expect(page.locator("#refRoot")).to_have_attribute("data-theme", color)
                for width in (2160, 2600):
                    page.set_viewport_size({"width": width, "height": 530})
                    page.evaluate(_LAYOUT_FRAME)
                    check_sidebar_shift_labels(page)
                    period = self.fold.locator("[data-period-selection]")
                    selection = period.input_value()
                    if selection.endswith(":single"):
                        period.select_option(selection.replace(":single", ":range"))
                    try:
                        check_sidebar_date_labels(page)
                    finally:
                        if selection.endswith(":single"):
                            period.select_option(selection)
                    self.record(
                        f"18-filter-shifts-{color}-{width}",
                        self.fold.locator(".filter-shift-group"),
                    )
        finally:
            theme.select_option(initial_theme, force=True)

    def check_fallback(self):
        page = self.page
        # The Figma widths exercise the current fallback: the wide report
        # leaves insufficient space at 2000 px for the minimum sidebar width.
        for width in (2000, 800, 720):
            page.set_viewport_size({"width": width, "height": 650})
            page.evaluate(_LAYOUT_FRAME)
            assert not page.evaluate("window.referenceFilters.atSide()"), width
            assert page.evaluate(
                "document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
            ), width
            if width != 720:
                self.record(f"18-filter-top-{width}", self.fold, scroll=False)
        assert self.placement.is_checked()


def check_filter_placement(page, record):
    """Exercise the same report controls as a pinned bar and as a sidebar."""
    layout = _FilterLayout(page, record)

    try:
        layout.check_top()
        check_report_keyboard_focus(page)
        scope = page.evaluate("JSON.stringify(window.referenceFilters.scope)")
        layout.check_scales()
        layout.check_themes()
        layout.check_fallback()
        assert page.evaluate("JSON.stringify(window.referenceFilters.scope)") == scope
    finally:
        layout.appearance(mode=layout.previous_placement, scale=layout.previous_size)
        page.evaluate("window.scrollTo(0,0)")
        if layout.fold.evaluate("el => el.open") != layout.previous_open:
            (
                layout.trigger
                if layout.trigger.is_visible()
                else page.locator("#summaryFilters")
            ).click()
        if layout.settings_already_open:
            layout.settings_button.click()


def check_report_keyboard_focus(page):
    """The sticky filter card must leave keyboard focus visible in the report."""
    page.set_viewport_size({"width": 720, "height": 530})
    page.evaluate("scrollTo({top:0,behavior:'instant'})")
    fold = page.locator("#reportShell .filter-fold")
    trigger = fold.locator(":scope > summary")
    (trigger if trigger.is_visible() else page.locator("#summaryFilters")).click()
    expect(fold).to_have_js_property("open", True)
    sort_buttons = page.locator("#s1 .division-sort:visible")
    first, second = sort_buttons.nth(0), sort_buttons.nth(1)
    for start, destination, key in [
        (first, second, "Tab"),
        (second, first, "Shift+Tab"),
    ]:
        start.focus()
        destination.evaluate("""el => {
          const button = el.getBoundingClientRect();
          const filter = document.querySelector('#reportShell > .report-filter').getBoundingClientRect();
          scrollBy({top:button.top - (filter.top + filter.bottom - button.height) / 2,behavior:'instant'});
        }""")
        page.keyboard.press(key)
        expect(destination).to_be_focused()
        page.evaluate(
            "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"
        )
        assert destination.evaluate("""el => {
          const box = el.getBoundingClientRect();
          return el.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
        }"""), (key, destination.bounding_box())
        expect(fold).to_have_js_property("open", True)
    trigger.press("Escape")
    expect(fold).to_have_js_property("open", False)


def check_sticky_table_header(page):
    """Verify that only the column labels stay pinned while scrolling."""
    result = page.evaluate("""() => {
      const host = document.createElement('div');
      host.className = 'sql-page-content';
      host.dataset.pageAxis = 'y';
      host.style.width = '340px';
      const dates = '01.01.2026 — 31.01.2026';
      const rows = Array.from({length:50}, (_, i) => ['Работа ' + (i + 1), String(i)]);
      window.unifiedUI.table(host, 'amount', dates, ['Работа','Показатель'], rows);
      const viewport = host.querySelector('.table-scroll');
      const table = viewport.querySelector('table');
      table.style.minWidth = '700px';
      const head = table.tHead, labels = head.rows[0], body = table.tBodies[0];
      document.body.append(host);
      try {
        const initialLeft = labels.cells[1].getBoundingClientRect().left;
        const initialBodyTop = body.rows[0].getBoundingClientRect().top;
        viewport.scrollTop = 100;
        viewport.scrollLeft = 70;
        const rect = head.getBoundingClientRect();
        return {
          vertical: Math.abs(rect.top - viewport.getBoundingClientRect().top) < 2 &&
            initialBodyTop - body.rows[0].getBoundingClientRect().top > 90,
          horizontal: initialLeft - labels.cells[1].getBoundingClientRect().left > 60 &&
            Math.abs(labels.cells[1].getBoundingClientRect().left - body.rows[0].cells[1].getBoundingClientRect().left) < 2,
          dates: head.rows.length === 1 && table.caption.textContent === dates,
        };
      } finally {
        host.remove();
      }
    }""")
    assert result == {"vertical": True, "horizontal": True, "dates": True}, result
