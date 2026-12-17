"""Measure settled analytics geometry and keep the frames that led to it."""

import json
from contextlib import contextmanager

from playwright.sync_api import expect
from reference_smoke import restore_viewport

TRACK = """({selectors, control, offset}) => {
  const scroller = document.scrollingElement;
  const target = document.querySelector(control);
  target.focus({preventScroll:true});
  window.scrollTo(0, scroller.scrollHeight - scroller.clientHeight - offset);
  const frames = [];
  const start = performance.now();
  let animation;
  const scope = window.referenceFilters.scope;
  function measure() {
    const boxes = Object.fromEntries(selectors.map(selector => {
      const node = document.querySelector(selector), rect = node?.getBoundingClientRect();
      return [selector, rect && {top:rect.top, height:rect.height, rendered:node.getClientRects().length > 0}];
    }));
    frames.push({
      ms:Math.round(performance.now() - start), scrollTop:scroller.scrollTop,
      scrollHeight:scroller.scrollHeight, clientHeight:scroller.clientHeight,
      focus:document.activeElement?.id || document.activeElement?.textContent.trim(),
      focused:document.activeElement === target, boxes, from:scope?.from, to:scope?.to,
      resultRows:document.querySelectorAll('#changesResults tbody tr').length
    });
  }
  return new Promise(resolve => requestAnimationFrame(() => {
    measure();
    function frame() { measure(); animation = requestAnimationFrame(frame); }
    animation = requestAnimationFrame(frame);
    window.finishAnalyticsGeometry = () => {
      cancelAnimationFrame(animation);
      delete window.finishAnalyticsGeometry;
      measure();
      return frames;
    };
    resolve();
  }));
}"""


def track(page, selector, components, offset, action, settled):
    page.evaluate(
        TRACK, {"selectors": components, "control": selector, "offset": offset}
    )
    try:
        action()
        settled()
        page.evaluate(
            "() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))"
        )
    finally:
        frames = page.evaluate("finishAnalyticsGeometry()")
    assert frames[0]["focused"] and frames[-1]["focused"], (
        selector,
        frames[0],
        frames[-1],
    )
    bottom = max(0, frames[0]["scrollHeight"] - frames[0]["clientHeight"] - offset)
    assert abs(frames[0]["scrollTop"] - bottom) <= 1, frames[0]
    return frames


@contextmanager
def analytics_geometry(page, directory, name):
    native = page.evaluate("({width:innerWidth,height:innerHeight})")
    viewport = page.viewport_size
    theme = page.locator("#appearanceTheme")
    scale = page.locator("#appearanceSize")
    original_theme, original_scale = theme.input_value(), scale.input_value()
    evidence = {"reports": page.evaluate("unifiedUI.snapshot.reports"), "cases": {}}
    try:
        scale.select_option("standard", force=True)
        yield evidence["cases"]
    finally:
        (directory / f"reference-analytics-geometry-{name}.json").write_text(
            json.dumps(evidence, ensure_ascii=False, indent=2), encoding="utf-8"
        )
        theme.select_option(original_theme, force=True)
        scale.select_option(original_scale, force=True)
        restore_viewport(page, viewport, native)


def geometry_window(page, theme, width, height):
    page.set_viewport_size({"width": width, "height": height})
    page.locator("#appearanceTheme").select_option(theme, force=True)
    expect(page.locator("#refRoot")).to_have_attribute("data-theme", theme)


def _settled_chart(page, state):
    expect(page.locator("#chartsContainer")).not_to_have_attribute("aria-busy", "true")
    expect(page.locator("#dataTable")).not_to_have_attribute("aria-busy", "true")
    expect(page.locator("#chartPanel")).to_have_attribute("data-empty", state)


def check_empty_chart_geometry(page, cases, state, *, stable=True):
    panel = "#chartPanel"
    components = [
        panel,
        '[data-detail-empty="chartPanel"]',
        "#chartHeightLabel",
        "#chartPeriodSpacingLabel",
        "#chartOrientationLabel",
        "#chartsContainer",
        "#dataTable",
    ]
    table = '#chartPanel [data-chart="table"]'
    # Start every measurement from the requested graph mode and the actual scroll limit.
    for theme, width, height in (
        ("light", 1016, 574),
        ("dark", 1016, 574),
        ("light", 1440, 710),
        ("dark", 1440, 710),
    ):
        geometry_window(page, theme, width, height)
        for mode in ("[data-reference-line]", '[data-chart="bar"]'):
            for offset in (0, 60):
                page.locator(f"{panel} {mode}").click()
                _settled_chart(page, state)
                frames = track(
                    page,
                    table,
                    components,
                    offset,
                    lambda: page.keyboard.press("Enter"),
                    lambda: _settled_chart(page, state),
                )
                expect(page.locator(table)).to_have_attribute("aria-pressed", "true")
                cases[f"{state}-{theme}-{width}-chart-{mode}-{offset}"] = frames
                if stable:
                    _assert_same_geometry(frames, panel)
                    assert all(
                        not frames[0]["boxes"][s]["rendered"] for s in components[2:5]
                    ), frames[0]
                    assert frames[-1]["boxes"][components[1]]["rendered"], frames[-1]


def _assert_same_geometry(frames, panel):
    first, last = frames[0], frames[-1]
    assert abs(first["scrollTop"] - last["scrollTop"]) <= 1, (first, last)
    assert abs(first["scrollHeight"] - last["scrollHeight"]) <= 1, (first, last)
    assert abs(first["boxes"][panel]["top"] - last["boxes"][panel]["top"]) <= 1, (
        first,
        last,
    )


def check_empty_changes_geometry(page, cases, *, stable=True):
    panel = "#s2 .changes-card"
    components = [
        panel,
        "#s2 .table-empty",
        "#s2 .match-note",
        "#referenceChangesMessage button",
        "#s2 .match-note button",
        "#s2 [data-sort]",
    ]
    down = page.locator('#s2 [data-change-direction="down"]')
    all_directions = '#s2 [data-change-direction="significant"]'
    heading = page.locator("#s2 .changes-heading h2")
    for theme, width, height in (
        ("light", 1016, 574),
        ("dark", 1016, 574),
        ("light", 1440, 710),
        ("dark", 1440, 710),
    ):
        geometry_window(page, theme, width, height)
        for offset in (0, 60):
            down.click()
            expect(heading).to_have_text("Снижение")
            expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(0)
            frames = track(
                page,
                all_directions,
                components,
                offset,
                lambda: page.keyboard.press("Enter"),
                lambda: expect(heading).to_have_text("Значимые изменения"),
            )
            cases[f"{theme}-{width}-changes-{offset}"] = frames
            if stable:
                _assert_same_geometry(frames, panel)
                assert (
                    not frames[0]["boxes"][components[3]]
                    and not frames[0]["boxes"][components[4]]
                ), frames[0]
                expect(page.locator("#referenceChangesMessage strong")).to_have_text(
                    "Нет сопоставимых позиций"
                )
            expect(page.locator("#s2 [data-sort]")).to_be_enabled()
    # A reset still has a distinct purpose after the user enters a search.
    search = page.locator("#s2 input[placeholder]")
    search.fill("несуществующая работа")
    reset = page.locator("#referenceChangesMessage").get_by_role(
        "button", name="Сбросить поиск и категорию"
    )
    expect(reset).to_be_visible()
    reset.press("Enter")
    expect(search).to_have_value("")


def chart_line_settings(page, *, change=False):
    line = page.locator("#chartPanel [data-reference-line]")
    line.click()
    expect(page.locator("#chartsContainer svg").first).to_be_visible()
    height = page.locator("#chartHeight")
    spacing = page.locator("#chartPeriodSpacing")
    expect(height).to_be_visible()
    expect(spacing).to_be_visible()
    if change:
        height.press("End")
        spacing.press("Home")
        expect(height).to_have_attribute("aria-valuetext", "640 px")
        expect(spacing).to_have_attribute("aria-valuetext", "24 px")
    return {"height": height.input_value(), "spacing": spacing.input_value()}


def check_populated_changes_controls(page):
    page.locator('#s2 [data-change-direction="down"]').press("Enter")
    expect(page.locator("#s2 .changes-heading h2")).to_have_text("Снижение")
    expect(
        page.locator("#s2 .match-note").get_by_role("button", name="Только значимые")
    ).to_be_visible()
    sort = page.locator("#s2 [data-sort]")
    sort.select_option("name")
    expect(page.locator("#s2")).not_to_have_attribute("aria-busy", "true")
    expect(sort).to_have_value("name")


def record_adjacent_change_geometry(page, cases):
    """Diagnose the change to a real result table separately from the empty-result fixes."""
    selector = "#changesMode"
    mode = page.locator(selector)
    more = page.locator("#changesMoreOptions")
    if not more.evaluate("node => node.open"):
        more.locator(":scope > summary").click()
    results = page.locator("#changesResults")
    components = [
        "#changes",
        "#changesMoreOptions",
        "#changesSummary",
        '[data-detail-empty="changes"]',
        "#changesResults",
        "#changesWarnings",
        "#changesSort",
    ]
    for theme in ("light", "dark"):
        geometry_window(page, theme, 1016, 574)
        for offset in (0, 60):
            mode.select_option("strong")
            expect(results).not_to_have_attribute("aria-busy", "true")
            expect(results.locator("tbody tr")).to_have_count(0)
            frames = track(
                page,
                selector,
                components,
                offset,
                lambda: mode.select_option("all"),
                lambda: expect(results.locator("tbody tr").first).to_be_visible(),
            )
            cases[f"{theme}-adjacent-{offset}"] = frames
            assert frames[-1]["resultRows"] > 0, frames[-1]
            expect(page.locator("#changesSort")).to_be_enabled()
    mode.select_option("strong")
