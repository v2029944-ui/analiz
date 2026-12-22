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


def _measure_choice_contrast(page, label, checkbox, select_all, checked, forced):
    expect(checkbox).to_be_checked(checked=checked)
    label.locator("span").hover()
    hover = label_colors(label)
    assert hover["hovered"], hover
    page.mouse.move(0, 0)
    # Tab from Select All through Clear to the first checkbox.
    select_all.focus()
    for _ in range(2):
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


# Evaluate the rendered row in both the browser harness and the installed WebView.
# No events are dispatched, so the picker selection and user preferences stay intact.
CHECKBOX_CONTRAST = """async box => {
  const html=document.documentElement,root=document.querySelector('#refRoot'),label=box.closest('label');
  const canvas=document.createElement('canvas');canvas.width=canvas.height=1;
  const ctx=canvas.getContext('2d',{willReadFrequently:true});
  function lum(color){
    ctx.clearRect(0,0,1,1);ctx.fillStyle=color;ctx.fillRect(0,0,1,1);
    const p=ctx.getImageData(0,0,1,1).data;
    if(p[3]!==255)throw Error('Transparent color '+color);
    const [r,g,b]=[...p].map(c=>c/255).map(c=>c<=.04045?c/12.92:((c+.055)/1.055)**2.4);
    return .2126*r+.7152*g+.0722*b;
  }
  const ratio=(a,b)=>(Math.max(lum(a),lum(b))+.05)/(Math.min(lum(a),lum(b))+.05);
  function surface(n){
    const layers=[];
    for(;n;n=n.parentElement){
      const c=getComputedStyle(n).backgroundColor;
      layers.unshift(c);
      if(c.startsWith('rgb('))break;
    }
    ctx.clearRect(0,0,1,1);
    for(const c of layers){ctx.fillStyle=c;ctx.fillRect(0,0,1,1)}
    const [r,g,b,a]=ctx.getImageData(0,0,1,1).data;
    if(a!==255)throw Error('No opaque background');
    return 'rgb('+[r,g,b]+')';
  }
  async function settleRow(){
    // Inherited colors and the surface can start separate transitions. Wait
    // for the live row, including its ancestors, without finishing unrelated UI.
    // Changing an inherited color can cancel and restart a descendant's
    // transition every frame. Count elapsed time, not cancelled transitions.
    const deadline=performance.now()+5000;
    let idle=0,pending=[];
    do{
      await new Promise(done=>requestAnimationFrame(done));
      const animations=label.getAnimations({subtree:true});
      for(let n=label.parentElement;n;n=n.parentElement)animations.push(...n.getAnimations());
      pending=animations.filter(a=>a instanceof CSSTransition&&a.playState!=='finished');
      idle=pending.length?0:idle+1;
      if(idle===2)return;
    }while(performance.now()<deadline);
    throw Error('Checkbox transitions did not settle: '+pending.map(a=>a.transitionProperty));
  }
  const out=[],saved=[html.dataset.theme,html.dataset.palette,html.dataset.design];
  const initial=[box.checked,box.indeterminate,box.disabled];
  const set=([theme,palette,design])=>{
    for(const node of [html,root])for(const [k,v] of Object.entries({theme,palette,design})){
      if(v===undefined)delete node.dataset[k];else node.dataset[k]=v;
    }
  };
  try{
    for(const theme of ['light','dark'])for(const palette of ['minimal','neon','paper','corporate','industrial','glass']){
      set([theme,palette,palette]);
      await settleRow();
      for(const state of ['unchecked','checked','mixed','disabled','disabledChecked','disabledMixed']){
        box.checked=state==='checked'||state==='disabledChecked';
        box.indeterminate=state==='mixed'||state==='disabledMixed';
        box.disabled=state.startsWith('disabled');
        if(!box.disabled)box.focus({preventScroll:true});
        await settleRow();
        const bg=surface(label),s=getComputedStyle(box),mark=getComputedStyle(box,'::before');
        const text=label.querySelector('span')||label;
        const sample={theme,palette,state,hover:label.matches(':hover'),focus:box.matches(':focus-visible'),
          boundary:ratio(s.borderLeftColor,bg),label:ratio(getComputedStyle(text).color,surface(text))};
        if(box.checked||box.indeterminate){
          sample.mark=mark.content==='none'||!parseFloat(mark.width)?0:ratio(mark.backgroundColor,s.backgroundColor);
        }
        if(sample.focus)sample.outline=s.outlineStyle==='none'?0:ratio(s.outlineColor,bg);
        out.push(sample);
      }
    }
  }finally{
    set(saved);[box.checked,box.indeterminate,box.disabled]=initial;
    await settleRow();
  }
  return out;
}"""


def check_marks(page, label, output):
    box = label.get_by_role("checkbox")
    evidence = []
    for hover in (False, True):
        if hover:
            label.hover()
        else:
            page.mouse.move(0, 0)
        page.keyboard.press("Tab")
        box.focus()
        expect(box).to_be_focused()
        label.evaluate("el=>Promise.all(el.getAnimations().map(a=>a.finished))")
        evidence.extend(box.evaluate(CHECKBOX_CONTRAST))
    (output / "reference-control-contrast.json").write_text(
        json.dumps(evidence, indent=2), encoding="utf-8"
    )
    for key in ("mark", "boundary", "outline", "label"):
        minimum = min((row for row in evidence if key in row), key=lambda row: row[key])
        print("Checkbox contrast", key, minimum)
        assert minimum[key] >= (4.5 if key == "label" else 3), minimum
    assert {row["hover"] for row in evidence} == {True, False}
    assert len(evidence) == 144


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
    select_all = sheet.get_by_role("button", name="Выбрать все", exact=True)
    committed = page.evaluate("referenceFilters.scope")
    expect(apply).to_be_disabled()
    evidence = []

    def check_palette(width, color, forced):
        page.emulate_media(forced_colors=forced, color_scheme=color)
        assert page.evaluate("matchMedia('(forced-colors:active)').matches") == (
            forced == "active"
        )
        picker.click()
        expect(sheet.locator('input[type="search"]')).to_have_count(0)
        expect(checkbox).to_be_focused()
        expect(checkbox).to_be_enabled()
        if width == 1016 and color == "light" and forced == "none":
            page.keyboard.press("Tab")
            check_marks(page, label, output)
            expect(select_all).to_be_visible()
        initial = checkbox.is_checked()
        for checked in (initial, not initial):
            hover, tab = _measure_choice_contrast(
                page, label, checkbox, select_all, checked, forced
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
