"""Drive the shared period disclosure from a detail tab."""

from playwright.sync_api import expect
from reference_data_smoke import (
    apply_filter_edits,
    choose_calendar_date,
    select_filter_period,
)


def common_filters(page):
    fold = page.locator("#reportShell .filter-fold")
    if not fold.evaluate("node => node.open"):
        trigger = fold.locator(":scope > summary")
        if not trigger.is_visible():
            trigger = page.locator("#summaryFilters")
        trigger.click()
    return fold


def choose_data(page, name, *, keyboard=True):
    data = common_filters(page).locator("#referenceData")
    expect(data).to_be_enabled()
    if keyboard:
        data.focus()
        data.press("Enter")
    else:
        data.click()
    option = page.locator("#sheet").get_by_role("button", name=name, exact=True)
    # A new draft disables Apply until the period request resolves.
    # Choosing the active source again can legitimately leave it disabled.
    changed = option.get_attribute("aria-pressed") != "true"
    if keyboard:
        option.focus()
        option.press("Enter")
    else:
        option.click()
    apply_filter_edits(page, required=changed)
    expect(data).to_have_text(name)
    page.wait_for_function(
        "name => referenceFilters.scope?.dataLabel === name", arg=name
    )


def common_period(page, unit, start, end=None, base=None):
    fold = common_filters(page)
    select_filter_period(fold, unit, "range" if end else "single")
    choose_calendar_date(page, fold.locator('[data-date="start"]'), start)
    if end:
        choose_calendar_date(page, fold.locator('[data-date="end"]'), end)
    if base:
        if base[0].isdigit():
            choose_calendar_date(page, fold.locator("[data-base-start]"), base)
        else:
            fold.locator("#sum-base").select_option(base)
    # The native calendar resolves after its dialog closes. An unchanged
    # selection can keep Apply disabled, but a different range must be applied.
    changed = fold.evaluate(
        """(form, [start, end, base]) => {
            const scope = window.referenceFilters.scope;
            const [kind, mode] = form.querySelector('[data-period-selection]').value.split(':');
            const period = date => window.referenceCalendar.period(date, kind);
            return !scope || scope.displayType !== kind || scope.overviewMode !== mode ||
                scope.from !== period(start)[0] || scope.to !== period(end || start)[1] ||
                Boolean(base && /^\\d/.test(base) && scope.baseFrom !== period(base)[0]);
        }""",
        [start, end, base],
    )
    apply_filter_edits(page, required=changed)
    if fold.evaluate("node => node.open") and not page.evaluate(
        "window.referenceFilters.atSide()"
    ):
        fold.locator(":scope > summary").click()
