"""Capture the real UI while completed analytics reads are delayed in the test renderer."""

import json
import re

from playwright.sync_api import expect
from reference_smoke import restore_viewport

FRAME_TRACE = """async ({panel, result, actions, reject}) => {
  const root = document.getElementById(panel);
  const output = document.getElementById(result);
  const empty = root.querySelector('[data-detail-empty]');
  const scroller = document.scrollingElement;
  const workspace = window.sharedWorkspace;
  const commands = new Set(panel === 'changes' ? ['unified_changes_page'] : [
    'native_analysis_ranking', 'native_analysis_timeline', 'native_analysis_work_timelines',
    'native_analysis_work_timeline', 'native_analysis_organization_trends'
  ]);
  const requests = [], frames = [];
  const nextFrame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const start = performance.now();
  function capture() {
    const bounds = root.getBoundingClientRect(), box = empty.getBoundingClientRect();
    frames.push({
      ms: Math.round(performance.now() - start), scrollTop: scroller.scrollTop,
      scrollHeight: scroller.scrollHeight, clientHeight: scroller.clientHeight,
      panelTop: bounds.top, panelHeight: bounds.height,
      panelVisible: bounds.top < innerHeight && bounds.bottom > 0 && bounds.height > 0,
      reason: root.dataset.empty ?? null, emptyVisible: box.height > 0,
      busy: output.getAttribute('aria-busy') === 'true',
      resultVisible: [output, panel==='chartPanel' ? document.getElementById('chartsContainer') : null]
        .some(node => node?.getClientRects().length > 0 && node.childElementCount > 0),
      chartSettings: panel==='chartPanel' ? ['chartHeightLabel','chartPeriodSpacingLabel']
        .map(id => document.getElementById(id).getBoundingClientRect().height > 0) : null,
      failure: output.textContent.includes('База данных занята'),
      activeElement: document.activeElement?.id || document.activeElement?.textContent.trim().slice(0,50),
      focused: document.activeElement === document.querySelector(actions.at(-1).selector)
    });
  }
  const invoke = async (command, args) => {
    if (!commands.has(command)) return workspace.invoke(command, args);
    const request = {command, started: performance.now() - start};
    if (command === 'unified_changes_page') {
      const {from, to} = args.request.query;
      Object.assign(request, {from, to});
    }
    requests.push(request);
    try {
      const response = await workspace.invoke(command, args);
      if (command === 'unified_changes_page') request.rows = response.rows.length;
      request.delayStarted = performance.now() - start;
      await new Promise(resolve => setTimeout(resolve, 160));
      if (reject) throw Object.assign(new Error('Synthetic delayed read'), {code:'busy'});
      return response;
    } catch (error) {
      request.error = error?.code ?? 'other';
      throw error;
    } finally {
      request.finished = performance.now() - start;
    }
  };
  const originalFocus = document.activeElement;
  try {
    window.sharedWorkspace = Object.create(workspace, {invoke:{value:invoke}});
    document.querySelector(actions.at(-1).selector).focus({preventScroll:true});
    window.scrollTo(0, scroller.scrollHeight);
    await nextFrame();
    await nextFrame();
    capture();
    for (const action of actions) {
      const previous = requests.length;
      const control = document.querySelector(action.selector);
      if (action.value === undefined) control.click();
      else {
        control.value = action.value;
        control.dispatchEvent(new Event('change', {bubbles:true}));
      }
      capture();
      if (action !== actions.at(-1)) {
        // The period lookup can span multiple frames. Wait until we hold a
        // real reply, so the next action cannot cancel the first read early.
        const deadline = performance.now() + 5000;
        while (requests[previous]?.delayStarted === undefined) {
          if (requests[previous]?.finished !== undefined || performance.now() >= deadline) {
            throw new Error('No delayed analytics reply for ' + action.selector);
          }
          await nextFrame();
          capture();
        }
      }
    }
    for (let frame=0; frame<1200; frame++) {
      await nextFrame();
      capture();
      if (!frames.at(-1).busy && requests.every(request => request.finished !== undefined) && frame>=2) break;
    }
    return {requests, frames};
  } finally {
    window.sharedWorkspace = workspace;
    originalFocus?.focus({preventScroll:true});
  }
}"""


def _check_refresh_requests(state, requests, actions):
    if state == "database":
        assert not requests, requests
    else:
        assert (
            requests and requests[-1]["finished"] - requests[-1]["delayStarted"] >= 155
        ), requests
        assert all(
            r.get("delayStarted") is not None or r.get("error") == "cancelled"
            for r in requests[:-1]
        ), requests
    if len(actions) > 1:
        assert len(requests) > 1 and requests[1]["started"] < requests[0]["finished"], (
            requests
        )


def _check_empty_reason(page, name, panel, state, requests, first):
    if state == "range" and panel == "changes":
        scope = page.evaluate(
            "() => { const {from,to}=referenceFilters.scope; return {from,to}; }"
        )
        assert all(
            (r["from"], r["to"]) == (scope["from"], scope["to"]) for r in requests
        ), (scope, requests)
        assert requests[-1]["rows"] == 0, requests
        # With both adjacent dates absent, SQLite can return zero candidate
        # pairs. The existing renderer then uses the filtered empty message.
        assert first["reason"] in ("range", "filtered"), (name, first)
    else:
        assert first["reason"] == state, (name, first)


def _check_empty_layout(name, frames, reject):
    first, last = frames[0], frames[-1]
    assert first["emptyVisible"], (name, first)
    pending = [f for f in frames if f["busy"] or not reject]
    assert all(
        f["reason"] == first["reason"] and f["panelVisible"] and f["emptyVisible"]
        for f in pending
    ), (name, pending)
    assert (
        max(f["panelTop"] for f in frames if not f["failure"])
        <= max(first["panelTop"], last["panelTop"]) + 2
    ), name


def check_analytics_refresh_frames(page, output, state, navigate):
    """Use the current range and a database prepared by the caller."""
    viewport, native = (
        page.viewport_size,
        page.evaluate("({width:innerWidth,height:innerHeight})"),
    )
    trace = {}

    def check(name, panel, result, actions, *, reject=False):
        current = page.locator("#" + result)
        expect(current).not_to_have_attribute("aria-busy", "true")
        frame = page.evaluate(
            FRAME_TRACE,
            {"panel": panel, "result": result, "actions": actions, "reject": reject},
        )
        trace[name] = frame
        requests, frames = frame["requests"], frame["frames"]
        first, last = frames[0], frames[-1]
        assert first["panelVisible"] and last["panelVisible"] and not last["busy"], name
        assert all(f["focused"] for f in frames), name
        _check_refresh_requests(state, requests, actions)
        if state in ("database", "range"):
            _check_empty_reason(page, name, panel, state, requests, first)
            _check_empty_layout(name, frames, reject)
        if reject:
            assert (
                last["failure"] and last["reason"] is None and not last["emptyVisible"]
            ), (name, last)
        if state == "populated":
            assert all(f["reason"] is None and f["resultVisible"] for f in frames), (
                name,
                frames,
            )

    try:
        page.set_viewport_size({"width": 1016, "height": 574})
        navigate(page, "chartPanel")
        line = "#chartPanel [data-reference-line]"
        bar = '#chartPanel [data-chart="bar"]'
        table = '#chartPanel [data-chart="table"]'
        for mode in (line, bar):
            page.locator(mode).click()
            if state == "populated":
                expect(page.locator("#chartsContainer svg").first).to_be_visible()
            else:
                expect(page.locator("#chartPanel")).to_have_attribute(
                    "data-empty", state
                )
            expect(page.locator("#dataTable")).not_to_have_attribute(
                "aria-busy", "true"
            )
            check(mode, "chartPanel", "dataTable", [{"selector": table}])
            if state == "populated":
                expect(page.locator("#dataTable table").first).to_be_visible()
        if state == "range":
            check(
                "chart-rapid",
                "chartPanel",
                "dataTable",
                [{"selector": bar}, {"selector": table}],
            )
            page.locator(bar).click()
            expect(page.locator("#dataTable")).not_to_have_attribute(
                "aria-busy", "true"
            )
            check(
                "chart-error",
                "chartPanel",
                "dataTable",
                [{"selector": table}],
                reject=True,
            )
        navigate(page, "changes")
        if state == "populated":
            more = page.locator("#changesMoreOptions")
            if not more.evaluate("node => node.open"):
                more.locator(":scope > summary").click()
            page.locator("#changesMode").select_option("all")
            expect(page.locator("#changesResults tbody tr").first).to_be_visible()
            check(
                "changes",
                "changes",
                "changesResults",
                [{"selector": "#changesSort", "value": "name"}],
            )
        else:
            direction = "#changesDirection"
            page.locator(direction).select_option("down")
            reason = re.compile("^(range|filtered)$") if state == "range" else state
            expect(page.locator("#changes")).to_have_attribute("data-empty", reason)
            check(
                "changes",
                "changes",
                "changesResults",
                [{"selector": direction, "value": "all"}],
            )
            if state == "range":
                check(
                    "changes-rapid",
                    "changes",
                    "changesResults",
                    [
                        {"selector": direction, "value": "down"},
                        {"selector": direction, "value": "all"},
                    ],
                )
                check(
                    "changes-error",
                    "changes",
                    "changesResults",
                    [{"selector": direction, "value": "down"}],
                    reject=True,
                )
    finally:
        context = page.evaluate("""() => {
          const {from, to} = window.referenceFilters.scope ?? {};
          return {from, to, reports: window.unifiedUI.snapshot?.reports,
            requestedSize: document.getElementById('refRoot').dataset.uiSize,
            viewport: [innerWidth, innerHeight]};
        }""")
        (output / f"reference-analytics-refresh-{state}.json").write_text(
            json.dumps(
                {"context": context, "cases": trace}, ensure_ascii=False, indent=2
            ),
            encoding="utf-8",
        )
        restore_viewport(page, viewport, native)
