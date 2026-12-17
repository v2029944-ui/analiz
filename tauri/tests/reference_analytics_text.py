"""Check text layout on the prepared and installed analytics screens."""

import json

from playwright.sync_api import expect
from reference_smoke import restore_viewport


def text_layout(locator, boundary):
    return locator.evaluate(
        """(text, boundary) => {
        const host = text.closest(boundary);
        const box = host.getBoundingClientRect();
        const range = document.createRange();
        range.selectNodeContents(text);
        const lines = [...range.getClientRects()];
        return {
            text: text.textContent,
            lines: lines.length,
            textRight: Math.max(...lines.map(line => line.right)),
            hostRight: box.right,
            fits: lines.length > 0 && lines.every(line =>
                line.left >= Math.max(0, box.left) - 1 && line.right <= Math.min(innerWidth, box.right) + 1 &&
                line.top >= box.top - 1 && line.bottom <= box.bottom + 1),
            hostOverflow: host.scrollWidth - host.clientWidth,
            documentOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
    }""",
        boundary,
    )


def check_analytics_text(page, output):
    viewport = page.viewport_size
    native_size = page.evaluate("({width:innerWidth,height:innerHeight})")
    theme, size = page.locator("#appearanceTheme"), page.locator("#appearanceSize")
    original_theme, original_size = theme.input_value(), size.input_value()
    comparison = page.locator("#comparison")
    dynamics = comparison.locator(".period-dynamics")
    caption = dynamics.locator(":scope > p:not([role])")
    expect(caption).to_contain_text(
        "Интервалы разной длины. Итоги относятся к разному времени."
    )
    graph = dynamics.get_by_role("button", name="Линии", exact=True)
    table = dynamics.get_by_role("button", name="Таблица точек", exact=True)
    initial_view = graph if graph.get_attribute("aria-pressed") == "true" else table
    tabs = page.locator("#analyticsTabs")
    metrics = page.locator("#usualMetrics")
    controls = metrics.get_by_role("checkbox")
    evidence, failures = [], []

    def sizes():
        for color in ("light", "dark"):
            theme.select_option(color, force=True)
            expect(page.locator("#refRoot")).to_have_attribute("data-theme", color)
            for scale in ("80", "90", "standard"):
                size.select_option(scale, force=True)
                expect(page.locator("#refRoot")).to_have_attribute(
                    "data-ui-size", scale
                )
                for width, height in ((720, 530), (1016, 574), (1920, 1080)):
                    page.set_viewport_size({"width": width, "height": height})
                    page.evaluate("document.fonts.ready")
                    page.evaluate(
                        "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"
                    )
                    yield {
                        "theme": color,
                        "scale": scale,
                        "width": width,
                        "height": height,
                    }

    def record(case, label, layout, *, single_line=False):
        row = {**case, "control": label, **layout}
        evidence.append(row)
        if (
            not layout["fits"]
            or layout["hostOverflow"] > 1
            or layout["documentOverflow"] > 1
            or single_line
            and layout["lines"] != 1
        ):
            failures.append(row)

    try:
        for case in sizes():
            graph.click()
            expect(graph).to_have_attribute("aria-pressed", "true")
            record(case, "caption in graph", text_layout(caption, ".period-dynamics"))
            graph.focus()
            page.keyboard.press("Tab")
            expect(table).to_be_focused()
            page.keyboard.press("Space")
            expect(table).to_have_attribute("aria-pressed", "true")
            record(case, "caption in table", text_layout(caption, ".period-dynamics"))
        initial_view.click()
        tabs.locator('[data-section="usualPanel"]').click()
        expect(metrics).to_be_visible()
        expect(controls).to_have_count(3)
        for case in sizes():
            for name in ("Сумма", "Количество", "Сумма / количество"):
                label = metrics.locator("label").filter(
                    has=page.get_by_role("checkbox", name=name, exact=True)
                )
                record(
                    case,
                    name,
                    text_layout(label.locator("span"), "label"),
                    single_line=True,
                )
            amount, count = controls.nth(0), controls.nth(1)
            amount_initial, count_initial = amount.is_checked(), count.is_checked()
            amount.click()
            expect(amount).to_be_checked(checked=not amount_initial)
            amount.focus()
            page.keyboard.press("Tab")
            expect(count).to_be_focused()
            assert count.evaluate("node => node.matches(':focus-visible')")
            page.keyboard.press("Space")
            expect(count).to_be_checked(checked=not count_initial)
            page.keyboard.press("Space")
            amount.click()
            expect(count).to_be_checked(checked=count_initial)
            expect(amount).to_be_checked(checked=amount_initial)
    finally:
        tabs.locator('[data-section="comparison"]').click()
        initial_view.click()
        theme.select_option(original_theme, force=True)
        size.select_option(original_size, force=True)
        restore_viewport(page, viewport, native_size)

    (output / "reference-analytics-text.json").write_text(
        json.dumps(evidence, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    assert not failures, (len(failures), failures[:4])
