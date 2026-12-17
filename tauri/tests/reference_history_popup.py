"""Exercise the floating organization list in adjacent-period history."""

from playwright.sync_api import expect


def check_history_organization_popup(
    page, *, exercise_input=False, keep_external_focus=False
):
    dropdown = page.locator("#changesOrganizations > details")
    owner = dropdown.locator("summary")
    menu = dropdown.locator(".multi-menu")
    checkbox = menu.get_by_role("checkbox").first
    expect(dropdown).to_have_js_property("open", False)
    owner.evaluate("""owner => {
        const header = document.getElementById('sharedHeader').getBoundingClientRect();
        const filter = document.querySelector('#reportShell > .report-filter').getBoundingClientRect();
        const box = owner.getBoundingClientRect();
        const edge = filter.left <= box.left && filter.right >= box.right ? Math.max(header.bottom, filter.bottom) : header.bottom;
        scrollBy(0, box.top - edge - 48);
    }""")
    owner.click()
    expect(checkbox).to_be_visible()
    selected = checkbox.is_checked()

    if exercise_input:
        initial = menu.evaluate(
            "el => ({documentY: scrollY, maximum: el.scrollHeight - el.clientHeight})"
        )
        if initial["maximum"] > 0:
            menu.hover(position={"x": 30, "y": 20})
            page.mouse.wheel(0, min(100, initial["maximum"]))
            page.wait_for_function(
                "document.querySelector('#changesOrganizations .multi-menu').scrollTop > 0"
            )
            assert page.evaluate("scrollY") == initial["documentY"]
            expect(dropdown).to_have_js_property("open", True)
        owner.focus()
        page.keyboard.press("Tab")
        expect(checkbox).to_be_focused()
        page.keyboard.press("Space")
        selected = not selected
        expect(checkbox).to_be_checked(checked=selected)
        page.keyboard.press("Escape")
        expect(dropdown).to_have_js_property("open", False)
        expect(owner).to_be_focused()
        owner.press("Enter")
        expect(dropdown).to_have_js_property("open", True)

    focus = page.locator('#sharedHeader .main-nav [aria-current="page"]')
    outside = page.locator("#refSettings")
    if keep_external_focus:
        outside.focus()
    else:
        checkbox.evaluate("node => node.focus({preventScroll:true})")
    trace = owner.evaluate("""async owner => {
        const details = owner.parentElement;
        const menu = details.querySelector('.multi-menu');
        const header = document.getElementById('sharedHeader');
        const filter = document.querySelector('#reportShell > .report-filter');
        function coveringEdge() {
            const reportBox = filter.getBoundingClientRect(), ownerBox = owner.getBoundingClientRect();
            const headerBottom = header.getBoundingClientRect().bottom;
            return reportBox.left <= ownerBox.left && reportBox.right >= ownerBox.right
                ? Math.max(headerBottom, reportBox.bottom) : headerBottom;
        }
        const box = owner.getBoundingClientRect(), initialY = scrollY;
        const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
        scrollTo(0, Math.round(scrollY + box.top - coveringEdge() + box.height / 2));
        await frame(); await frame();
        const edge = coveringEdge();
        const partial = {open:details.open, ownerBottom:owner.getBoundingClientRect().bottom};
        const start = scrollY, target = Math.ceil(start + partial.ownerBottom - edge + 8);
        const firstFrame = new Promise(resolve => {
            const afterScroll = () => requestAnimationFrame(() => resolve(details.open));
            window.addEventListener('scroll', afterScroll, {once:true});
            scrollTo(0, target);
            if (scrollY === start) {
                window.removeEventListener('scroll', afterScroll);
                resolve(details.open);
            }
        });
        const firstFrameOpen = await firstFrame;
        await frame();
        const protectedPoint = document.elementFromPoint((box.left + box.right) / 2, edge - 1);
        return {partial, initialY, target, edge, firstFrameOpen, open:details.open, y:scrollY,
                ownerBottom:owner.getBoundingClientRect().bottom, overlaps:menu.contains(protectedPoint)};
    }""")
    assert (
        trace["partial"]["open"] and trace["partial"]["ownerBottom"] > trace["edge"]
    ), trace
    assert (
        trace["ownerBottom"] < trace["edge"] and abs(trace["y"] - trace["target"]) <= 1
    ), trace
    assert (
        not trace["firstFrameOpen"] and not trace["open"] and not trace["overlaps"]
    ), trace
    expect(outside if keep_external_focus else focus).to_be_focused()
    page.evaluate("y => scrollTo(0, y)", trace["initialY"])
    expect(dropdown).to_have_js_property("open", False)
    owner.click()
    expect(checkbox).to_be_checked(checked=selected)
    checkbox.evaluate("node => node.focus({preventScroll:true})")
    if exercise_input:
        page.keyboard.press("Space")
    page.keyboard.press("Escape")
    expect(owner).to_be_focused()
    return trace
