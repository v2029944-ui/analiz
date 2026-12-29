"""Exercise the A/B confirmation inside the prepared or installed renderer."""

from playwright.sync_api import expect


def answer_parts_import(page, *, accept):
    dialog = page.get_by_role("dialog", name="Подтверждение импорта", exact=True)
    expect(dialog).to_be_visible()
    assert dialog.evaluate("d => d.matches(':modal')")
    message = dialog.locator("#excelImportDialogText").inner_text()
    assert "Повторно проверить Excel и сохранить" in message, message
    cancel = dialog.get_by_role("button", name="Отмена", exact=True)
    submit = dialog.get_by_role("button", name="Проверить и сохранить", exact=True)
    expect(cancel).to_be_focused()
    expect(submit).to_be_in_viewport(ratio=1)
    (submit if accept else cancel).click()
    expect(dialog).to_have_count(0)
    return message
