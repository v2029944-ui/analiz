"""Measure the real organization picker in Chromium or installed WebView2."""

import json
import re

from playwright.sync_api import expect


def label_colors(label):
    colors = label.evaluate("""async label => {
        await Promise.all(label.getAnimations().map(animation => animation.finished));
        const caption = label.querySelector('span');
        const layers = [];
        for (let surface = caption; surface; surface = surface.parentElement) {
            const background = getComputedStyle(surface).backgroundColor;
            layers.push(background);
            if (background.startsWith('rgb(')) break;
        }
        return {foreground: getComputedStyle(caption).color, layers, hovered: label.matches(':hover')};
    }""")

    def parse(color):
        match = re.fullmatch(r"rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)", color)
        assert match, color
        return [int(channel) for channel in match.groups()[:3]], float(match[4] or 1)

    def luminance(rgb):
        channels = [channel / 255 for channel in rgb]
        linear = [
            c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
            for c in channels
        ]
        return sum(
            channel * weight
            for channel, weight in zip(linear, (0.2126, 0.7152, 0.0722), strict=True)
        )

    layers = colors.pop("layers")
    background, opacity = parse(layers[-1])
    assert opacity == 1, layers
    for layer in reversed(layers[:-1]):
        rgb, alpha = parse(layer)
        background = [
            front * alpha + back * (1 - alpha)
            for front, back in zip(rgb, background, strict=True)
        ]
    foreground, opacity = parse(colors["foreground"])
    assert opacity == 1, colors
    dark, light = sorted((luminance(foreground), luminance(background)))
    return {
        **colors,
        "background": "rgb(" + ", ".join(str(round(c)) for c in background) + ")",
        "contrast": (light + 0.05) / (dark + 0.05),
    }


def _measure_choice_contrast(page, label, checkbox, search, checked, forced):
    expect(checkbox).to_be_checked(checked=checked)
    label.locator("span").hover()
    hover = label_colors(label)
    assert hover["hovered"], hover
    page.mouse.move(0, 0)
    # Move from search through the two bulk actions onto the first row.
    search.focus()
    for _ in range(3):
        page.keyboard.press("Tab")
    expect(checkbox).to_be_focused()
    assert checkbox.evaluate("""node => node.matches(':focus-visible') &&
                            getComputedStyle(node).outlineStyle !== 'none' &&
                            parseFloat(getComputedStyle(node).outlineWidth) > 0""")
    tab = label_colors(label)
    assert not tab["hovered"], tab
    if forced == "none":
        assert hover["background"] != tab["background"], (
            hover,
            tab,
        )
    return hover, tab


def _check_contrast_evidence(output, evidence):
    (output / "reference-organization-contrast.json").write_text(
        json.dumps(evidence, indent=2), encoding="utf-8"
    )
    failures = [
        case
        for case in evidence
        if min(case["hover"]["contrast"], case["tab"]["contrast"]) < 4.5
    ]
    assert not failures, failures


def check_organization_contrast(page, fold, output):
    viewport = page.viewport_size
    assert viewport, "Set a test viewport before checking the organization picker"
    theme = page.locator("#appearanceTheme")
    original_theme = theme.input_value()
    picker = fold.locator('[data-pick="orgs"]')
    measure = fold.locator("[data-measure]")
    original_measure = measure.input_value()
    draft_measure = "count" if original_measure == "amount" else "amount"
    apply = fold.locator("[data-apply-filters]")
    sheet = page.locator("#sheet")
    label = sheet.locator(".filter-checkboxes > label").first
    checkbox = label.get_by_role("checkbox")
    search = sheet.get_by_role("searchbox")
    committed = page.evaluate("referenceFilters.scope")
    expect(apply).to_be_disabled()
    evidence = []

    def check_palette(width, color, forced):
        page.emulate_media(forced_colors=forced, color_scheme=color)
        assert page.evaluate("matchMedia('(forced-colors:active)').matches") == (
            forced == "active"
        )
        picker.click()
        expect(search).to_be_focused()
        expect(checkbox).to_be_enabled()
        initial = checkbox.is_checked()
        for checked in (initial, not initial):
            hover, tab = _measure_choice_contrast(
                page, label, checkbox, search, checked, forced
            )
            evidence.append(
                {
                    "width": width,
                    "theme": color,
                    "forcedColors": forced,
                    "checked": checked,
                    "hover": hover,
                    "tab": tab,
                }
            )
            if checked == initial:
                page.keyboard.press("Space")
        page.keyboard.press("Escape")
        expect(sheet).to_be_hidden()
        expect(picker).to_be_focused()
        expect(measure).to_have_value(draft_measure)
        expect(apply).to_be_enabled()
        assert page.evaluate("referenceFilters.scope") == committed
        picker.click()
        expect(checkbox).to_be_checked(checked=initial)
        page.keyboard.press("Escape")
        expect(picker).to_be_focused()

    try:
        measure.select_option(draft_measure)
        expect(apply).to_be_enabled()
        for width in (720, 1016):
            page.set_viewport_size({"width": width, "height": 574})
            assert page.evaluate("innerWidth") == width
            for color in ("light", "dark"):
                theme.select_option(color, force=True)
                expect(page.locator("#refRoot")).to_have_attribute("data-theme", color)
                for forced in ("none", "active"):
                    check_palette(width, color, forced)
    finally:
        if sheet.is_visible():
            page.keyboard.press("Escape")
        page.emulate_media(forced_colors="null", color_scheme="null")
        page.set_viewport_size(viewport)
        theme.select_option(original_theme, force=True)
        measure.select_option(original_measure)
    expect(apply).to_be_disabled()
    _check_contrast_evidence(output, evidence)
