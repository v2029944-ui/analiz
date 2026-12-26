"""Measure actions against the same deterministic, synthetic IPC transport."""

from statistics import median
from time import perf_counter

from shared_period_controls import common_filters, common_period, select_standard_report

# Check the actual cards as well as the committed scope. A settled promise or a
# previous frame alone is not a valid finish line.
READY = r"""([from, to, size, sum, count]) => {
  const scope = window.referenceFilters?.scope;
  const root = document.querySelector('#s1');
  const numbers = Array.from(document.querySelectorAll('#s1 .metric-value'),
    e => Number(e.textContent.replace(/\s/g, '').replace(',', '.')));
  return scope?.from === from && scope.to === to && scope.organizations.length === size &&
    (size !== 1 || scope.organizations[0] === 'Север') &&
    root?.getClientRects().length && root.getAttribute('aria-busy') === 'false' &&
    numbers[0] === sum && numbers[1] === count;
}"""
FRAMES = """() => new Promise(resolve => requestAnimationFrame(() =>
  requestAnimationFrame(() => resolve(true))))"""


def measure(page, action, expected):
    start = perf_counter()
    action()
    page.wait_for_function(READY, arg=expected, timeout=15000)
    page.evaluate(FRAMES)
    elapsed = (perf_counter() - start) * 1000
    if not page.evaluate(READY, expected):
        raise AssertionError(f"Result changed during rendering: {expected}")
    return round(elapsed, 2)


def shift_period(filters):
    filters.locator('[data-shift="1"]').click()
    # The IPC response stages the new dates asynchronously. Playwright waits
    # for an actionable button instead of skipping a temporarily disabled one.
    filters.locator("[data-apply-filters]").click(timeout=15000)


def trial(page, *, historical=False):
    def open_summary():
        page.goto("https://desktop.local.test/")
        select_standard_report(page, historical=historical)

    opening = measure(
        page,
        open_summary,
        ["2024-03-04", "2024-03-10", 4, 2800, 224],
    )
    common_period(page, "День", "2024-02-01", "2024-02-04", base="2024-01-01")
    page.wait_for_function(READY, arg=["2024-02-01", "2024-02-04", 4, 1312, 128])
    filters = common_filters(page)
    period = measure(
        page,
        lambda: shift_period(filters),
        ["2024-02-05", "2024-02-08", 4, 1568, 128],
    )
    division = measure(
        page,
        lambda: page.evaluate("referenceFilters.setOrganizations(['Север'])"),
        ["2024-02-05", "2024-02-08", 1, 368, 32],
    )
    return {"summary": opening, "period": period, "division": division}


def summarize(rows):
    result = {}
    for key in rows[0]:
        samples = [row[key] for row in rows[2:]]
        if len(samples) != 7:
            raise ValueError("Require a cold pass, one warmup and seven samples")
        result[key] = {
            "cold_ms": rows[0][key],
            "warmup_ms": rows[1][key],
            "samples_ms": samples,
            "median_ms": median(samples),
            "min_ms": min(samples),
            "max_ms": max(samples),
        }
    return result


def benchmark(page, fixture_paths, serve, delay_ms, *, historical=False):
    page.route("https://desktop.local.test/**", serve)
    # Install in one script so the optional delay wraps the fixture before boot.
    script = "\n;\n".join(path.read_text(encoding="utf-8") for path in fixture_paths)
    if delay_ms:
        script += """
        ;(() => {
          const core = window.__TAURI__.core;
          const invoke = core.invoke.bind(core);
          core.invoke = async (...args) => {
            await new Promise(resolve => setTimeout(resolve, DELAY_MS));
            return invoke(...args);
          };
        })();
        """.replace("DELAY_MS", str(delay_ms))
    page.add_init_script(script=script)
    return summarize([trial(page, historical=historical) for _ in range(9)])
