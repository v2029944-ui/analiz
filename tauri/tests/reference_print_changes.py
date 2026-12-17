"""Check the filtered rows handed to the native print UI on the installed application."""

import json

from playwright.sync_api import expect
from reference_history_popup import check_history_organization_popup
from reference_print_probe import probe_reference_print


def _check_change_controls(page, output, rows, names):
    screen = page.locator("#s2")
    directions = screen.get_by_role("group", name="Направление изменения")
    buttons = directions.get_by_role("button")
    expect(buttons).to_have_text(["Рост · 51", "Снижение · 0", "Все · 51"])
    expect(buttons.nth(2)).to_have_attribute("aria-pressed", "true")
    buttons.first.focus()
    page.keyboard.press("Tab")
    expect(buttons.nth(1)).to_be_focused()
    page.keyboard.press("Space")
    expect(buttons.nth(1)).to_have_attribute("aria-pressed", "true")
    expect(buttons.nth(1)).to_be_focused()
    expect(rows).to_have_count(0)
    buttons.first.click()
    expect(buttons.first).to_have_attribute("aria-pressed", "true")
    expect(rows.locator("td:first-child")).to_have_text(names[:50])
    buttons.last.click()
    expect(buttons.last).to_have_attribute("aria-pressed", "true")
    expect(rows.locator("td:first-child")).to_have_text(names[:50])

    viewport = page.evaluate("({width:innerWidth,height:innerHeight})")
    root = page.locator("#refRoot")
    page.locator("#refSettings").click()
    original_theme = page.locator("#appearanceTheme").input_value()
    original_scale = page.locator("#appearanceSize").input_value()
    page.locator("#backBtn").click()
    try:
        for width in (1280, 720):
            page.set_viewport_size({"width": width, "height": viewport["height"]})
            for theme in ("light", "dark"):
                for scale in ("standard", "90", "80"):
                    page.locator("#refSettings").click()
                    page.locator(
                        f'input[name="appearanceThemeChoice"][value="{theme}"]'
                    ).check()
                    page.locator(
                        f'input[name="appearanceSizeChoice"][value="{scale}"]'
                    ).check()
                    page.locator("#backBtn").click()
                    expect(root).to_have_attribute("data-theme", theme)
                    expect(root).to_have_attribute("data-ui-size", scale)
                    expect(directions).to_be_visible()
                    frame = directions.evaluate("""group => {
                        const style=getComputedStyle(group), bounds=group.getBoundingClientRect();
                        const buttons=[...group.querySelectorAll('button')].map(button=>{
                            const rect=button.getBoundingClientRect();
                            return rect.left>=bounds.left && rect.right<=bounds.right &&
                                button.scrollWidth<=button.clientWidth+1;
                        });
                        return [style.borderTopStyle,parseFloat(style.borderTopWidth)>0,group.scrollWidth<=group.clientWidth+1,buttons];
                    }""")
                    assert frame == ["solid", True, True, [True] * 3], (
                        width,
                        theme,
                        scale,
                        frame,
                    )
                    active = buttons.last.evaluate("""button=>[getComputedStyle(button).backgroundColor,
                        getComputedStyle(button.parentElement).backgroundColor]""")
                    assert active[0] not in (active[1], "rgba(0, 0, 0, 0)"), active
                    threshold = screen.get_by_role(
                        "button", name="Порог: 30%", exact=True
                    )
                    threshold.click()
                    dialog = page.locator("#sheet[open]")
                    slider = dialog.get_by_role(
                        "slider", name="Порог изменения", exact=False
                    )
                    expect(slider).to_have_value("30")
                    expect(
                        dialog.get_by_role("spinbutton", name="Минимум количества")
                    ).to_have_value("5")
                    expect(
                        dialog.get_by_role("spinbutton", name="Минимум суммы")
                    ).to_have_value("1000")
                    spacing = dialog.locator("#dialogBody").evaluate(
                        "node=>[node.clientWidth,node.scrollWidth]"
                    )
                    assert spacing[1] <= spacing[0] + 1, (width, theme, scale, spacing)
                    slider.press("ArrowRight")
                    expect(slider).to_have_value("31")
                    expect(dialog.locator("output")).to_have_text("31%")
                    style = slider.evaluate("""node=>{const s=getComputedStyle(node);
                        return [s.accentColor,node.matches(':focus-visible'),s.outlineStyle,parseFloat(s.outlineWidth)>0];
                    }""")
                    assert style[0] != "auto" and style[1:] == [True, "solid", True], (
                        style
                    )
                    if width == 720 and scale == "standard":
                        dialog.screenshot(
                            path=str(output / f"reference-change-threshold-{theme}.png")
                        )
                    page.keyboard.press("Escape")
                    expect(dialog).to_have_count(0)
                    expect(threshold).to_be_focused()
                    if width == 720 and scale == "standard":
                        screen.locator(".card-heading").screenshot(
                            path=str(
                                output / f"reference-change-directions-{theme}.png"
                            )
                        )
        page.emulate_media(forced_colors="active")
        try:
            threshold.click()
            slider.press("ArrowRight")
            expect(slider).to_have_value("31")
            assert slider.evaluate("""node=>matchMedia('(forced-colors: active)').matches &&
                getComputedStyle(node).accentColor==='auto' && getComputedStyle(node).outlineStyle==='solid'
            """)
            dialog.get_by_role("button", name="Применить", exact=True).click()
            expect(dialog).to_have_count(0)
            expect(
                screen.get_by_role("button", name="Порог: 31%", exact=True)
            ).to_be_visible()
            expect(rows.locator("td:first-child")).to_have_text(names[:50])
        finally:
            page.emulate_media(forced_colors="none")
    finally:
        if page.locator("#sheet[open]").count():
            page.keyboard.press("Escape")
        if not page.locator("#storage").is_visible():
            page.locator("#refSettings").click()
        page.locator(
            f'input[name="appearanceThemeChoice"][value="{original_theme}"]'
        ).check()
        page.locator(
            f'input[name="appearanceSizeChoice"][value="{original_scale}"]'
        ).check()
        page.locator("#backBtn").click()
        page.set_viewport_size(viewport)


def check_print_all_changes(page, temporary, output, pid, api, make_workbook, open_day):
    snapshot = api(page, "nativeSettingsBootstrap")
    page_size = 50
    positions = range(1, page_size + 2)
    names = [f"Позиция {i:02d}" for i in positions]
    quantity, base_amount = 10 * len(names), 100 * len(names)
    totals = [quantity, base_amount, quantity, base_amount + 1000 * sum(positions)]
    rows = [
        ["Работа", "2019-02-01", "2019-02-01", "2019-02-02", "2019-02-02"],
        ["", "Количество", "Сумма", "Количество", "Сумма"],
        [snapshot["org_names"][0], *totals],
    ]
    rows.extend([name, 10, 100, 10, 100 + i * 1000] for i, name in enumerate(names, 1))
    rows.extend([org, 0, 0, 0, 0] for org in snapshot["org_names"][1:])
    rows.append(["Итого", *totals])
    source = temporary / "print-changes.xlsx"
    source.write_bytes(make_workbook(rows))
    options = {
        "year": 2019,
        "sheets": [],
        "mappings": {},
        "organizations": snapshot["org_names"],
    }
    preview = api(page, "nativeWideImportPreview", str(source), options)
    assert preview["reportCount"] == 2 and preview["conflicts"]["new_reports"] == 2, (
        preview
    )
    saved = api(
        page,
        "nativeWideImportApply",
        str(source),
        options,
        preview["reviewToken"],
        {"replaceExact": False, "acceptCrossType": False, "acceptQuality": False},
    )
    assert saved["reports"] == 2, saved
    page.evaluate("window.unifiedUI.refresh()")
    open_day(page, "2019-02-02")
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Анализ изменений", exact=True
    ).click()
    page.locator("#s2 [data-sort]").select_option("name")
    on_screen = page.locator("#s2 .changes-card tbody tr")
    expect(on_screen).to_have_count(page_size)
    expect(on_screen.first).to_contain_text(names[0])
    expect(on_screen.last).to_contain_text(names[page_size - 1])
    search = page.locator("#s2 input[placeholder]")
    # Capture action availability in the input event, before the debounced SQL read.
    search.evaluate("""input => input.addEventListener('input', () => {
      const screen = document.getElementById('s2');
      const print = Array.from(screen.querySelectorAll('button')).find(b => b.textContent.includes('Печать'));
      const csv = screen.querySelector('[data-export-changes]');
      window.searchActionState = [
        screen.getAttribute('aria-busy'),
        Boolean(print.disabled || print.closest('[inert]')),
        Boolean(csv.disabled || csv.closest('[inert]'))
      ];
    }, {once:true})""")
    search.fill(names[-1])
    assert page.evaluate("window.searchActionState") == ["true", True, True]
    expect(on_screen).to_have_count(1)
    expect(on_screen.first).to_contain_text(names[-1])
    search.fill("")
    expect(on_screen).to_have_count(page_size)
    expect(on_screen.first).to_contain_text(names[0])
    page.evaluate("""() => {
      window.printedChangeRows = [];
      addEventListener('beforeprint', () => {
        window.printedChangeRows.push(Array.from(document.querySelectorAll(
          '#referencePrintDocument .print-changes tbody tr'), row => row.cells[0].textContent));
      });
    }""")
    probe_dir = output / "reference-print-changes"
    probe = probe_reference_print(page, probe_dir, pid, screen="#s2")
    assert probe["status"] == "observed-cancel-reopen-escape-and-focus", probe["status"]
    captured = page.evaluate("window.printedChangeRows")
    assert len(captured) >= 2 and all(batch == names for batch in captured), captured
    expect(on_screen).to_have_count(page_size)
    expect(on_screen.first).to_contain_text(names[0])
    (output / "reference-print-51.json").write_text(
        json.dumps(captured, ensure_ascii=False), encoding="utf-8"
    )
    _check_change_controls(page, output, on_screen, names)
    viewport = page.viewport_size
    page.locator("#referenceAdjacentHistory").click()
    page.locator("#changesMoreOptions > summary").click()
    page.locator("#changesMode").select_option("all")
    expect(page.locator("#changesResults table").first).to_be_visible()
    page.locator("#changesMoreOptions > summary").click()
    try:
        page.set_viewport_size({"width": 1016, "height": 574})
        proof = check_history_organization_popup(page)
        (output / "reference-history-organization-popup.json").write_text(
            json.dumps(proof, indent=2), encoding="utf-8"
        )
    finally:
        page.set_viewport_size(viewport)
