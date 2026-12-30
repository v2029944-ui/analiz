"""Check the prepared renderer using a synthetic desktop transport."""

import os
import shutil
import subprocess
import tempfile
from mimetypes import guess_type
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright
from parts_import_dialog import answer_parts_import

root = Path(__file__).resolve().parents[2]


def expect_import_heading(page, title):
    heading = page.get_by_role("heading", name=title, exact=True)
    expect(heading).to_be_focused()
    expect(heading).to_be_in_viewport(ratio=1)
    assert heading.evaluate("""h => h.getBoundingClientRect().top >=
        document.querySelector('#sharedHeader .app-header').getBoundingClientRect().bottom"""), (
        title
    )


fixture = (
    (root / "tests/fixtures/import-transport.js").read_text()
    + "\n"
    + (root / "tests/fixtures/calendar-transport.js").read_text()
    + "\n"
    + (root / "tests/fixtures/period-dynamics-desktop.js").read_text()
)
extra = r"""
const oldInvoke=window.__TAURI__.core.invoke.bind(window.__TAURI__.core);
const parts=window.partsFixture={mode:'shared',available:true,pending:false,report_parts:true,folder:'/fixture/team',generation:2,workspace_token:'fixture',calls:[],names:['Подрядчик','Собственные работы'],conflict:false,selectedPath:'/fixture/a.xlsx',confirm:true};
let reviewed;
window.__TAURI__.core.invoke=async (cmd,args={})=>{
 if(cmd==='native_import_form')return window.importFixture.nativeImportForm(args.form);
 if(cmd==='native_import_periods')return window.importFixture.nativeImportPeriods(args.kind,args.start,args.count);
 if(cmd.startsWith('native_parts_import')||cmd==='shared_workspace_rename_parts_source')parts.calls.push([cmd,args]);
 if(cmd==='shared_workspace_status'||cmd==='shared_workspace_sync')return {...parts};
 if(cmd==='native_parts_import_sources')return parts.names.map((name,i)=>({id:['a','b'][i],name}));
 if(cmd==='shared_workspace_rename_parts_source'){
   if(!args.name.trim()||parts.names.includes(args.name))throw Error('Такое название уже существует.');
   parts.names[args.sourceId==='a'?0:1]=args.name;parts.generation++;parts.workspace_token='renamed';fixture.revision++;return {...parts};
 }
 if(cmd==='native_parts_import_preview'){
   if(args.source==='/fixture/wide-invalid.xlsx')throw Error('Проверьте столбцы Excel.');
   const day=args.options.kind==='wide'?(args.source==='/fixture/wide-rest.xlsx'?'2024-01-07':'2024-01-06'):args.options.options.start;
   // The native Apply rechecks the plan and returns a complete PartsImportReview.
   const preview=plan=>{
     reviewed={source:args.source,plan:{...plan,revision:fixture.revision,sourceName:args.source.split('/').pop()}};
     return structuredClone(reviewed.plan);
   };
   if(args.replaceLegacy)return preview({
    reviewToken:'e'.repeat(128),source:{id:args.sourceId,name:parts.names[0]},reportCount:1,
    replacementCount:0,otherSourceCount:0,changedCount:1,quality:{},
    sampleDays:[{day,replaces:false,sourceAmount:null,sourceIncompleteAmount:{knownAmount:100},
       combinedAmount:null,combinedIncompleteAmount:{knownAmount:100}}],
    legacyReplacement:{reportId:'legacy-day',day,previousAmount:null,activeAmount:null,missingSource:parts.names[1]},
    legacyPreviousIncompleteAmount:{knownAmount:160}
   });
   if(parts.conflict&&day==='2024-01-06')throw Error('2024-01-06: За эту дату уже есть дневной отчёт без источника.');
   return preview({reviewToken:'f'.repeat(128),source:{id:args.sourceId,name:parts.names[args.sourceId==='a'?0:1]},reportCount:1,replacementCount:1,otherSourceCount:1,changedCount:1,quality:{},
    otherSource:{id:args.sourceId==='a'?'b':'a',name:parts.names[args.sourceId==='a'?1:0]},
    jointDays:{[day]:{manualColumns:false,matchingFileOrData:true,replaces:true}},workReductions:{[day]:{"Север":{"Снятая работа":[1,0]}}},sampleDays:[{day,replaces:true,previousAmount:100,sourceAmount:130,combinedAmount:190}]});
 }
 if(cmd==='native_parts_import_apply'){
   if(!reviewed||args.source!==reviewed.source||args.sourceId!==reviewed.plan.source.id||
      args.reviewToken!==reviewed.plan.reviewToken||fixture.revision!==reviewed.plan.revision)
     throw Error('Stale or mismatched review');
   const result=structuredClone(reviewed.plan);
   reviewed=null;parts.generation++;fixture.revision++;return result;
 }
 if(cmd==='native_import_sheets')return [{name:'Дни',component:'xl/worksheets/sheet1.xml'}];
 if(cmd==='native_legacy_import_sheets')return ['xl/worksheets/sheet1.xml'];
 if(cmd==='native_legacy_import_preview')return {reviewToken:'a'.repeat(64),reportCount:1,rowCount:1,conflicts:{},quality:{}};
 if(cmd==='native_import_source_context')return null;
 return oldInvoke(cmd,args);
};
window.__TAURI__.dialog.open=async()=>parts.selectedPath;
window.__TAURI__.dialog.save=async()=>{parts.backupPickers=(parts.backupPickers||0)+1;return parts.backupDestination;};
window.confirm=message=>{parts.confirmText=message;return parts.confirm;};
"""

with tempfile.TemporaryDirectory() as prepared, sync_playwright() as pw:
    web = Path(prepared).resolve()
    subprocess.run(
        [
            "node",
            "-e",
            'require("./tauri/prepare.cjs").prepare({output:process.argv[1]})',
            prepared,
        ],
        cwd=root,
        check=True,
    )
    browser = pw.chromium.launch(
        executable_path=os.environ.get("ANALIZ_QA_BROWSER") or shutil.which("chromium")
    )
    page = browser.new_page(viewport={"width": 1360, "height": 900})

    def serve(route):
        name = urlsplit(route.request.url).path.lstrip("/") or "index.html"
        path = (web / name).resolve()
        if web in path.parents and path.is_file():
            route.fulfill(
                path=path,
                content_type=guess_type(path)[0] or "application/octet-stream",
            )
        else:
            route.abort()

    page.route("https://desktop.local.test/**", serve)
    page.add_init_script(fixture + "\n" + extra)
    page.goto("https://desktop.local.test/")
    page.wait_for_function("window.appReady")
    page.evaluate("referenceDesktop.openPanel('storage')")
    expect(page.locator("#reportPartsSettings")).to_be_visible()
    first = page.locator("#reportPartsNames input").first
    expect(first).to_have_value("Подрядчик")
    gaps = page.locator("#reportPartsNames > div").evaluate_all("""rows => rows.map(row =>
        row.querySelector('button').getBoundingClientRect().top -
        row.querySelector('input').getBoundingClientRect().bottom)""")
    assert len(gaps) == 2 and min(gaps) >= 6, gaps
    first.fill("Собственные работы")
    page.locator("#reportPartsNames button").first.click()
    expect(page.locator("#reportPartsSettingsStatus")).to_contain_text("уже существует")
    first.fill("База A")
    page.locator("#reportPartsNames button").first.click()
    expect(page.locator("#reportPartsNames input").first).to_have_value("База A")
    page.wait_for_function("sharedWorkspace.state.workspace_token === 'renamed'")
    page.evaluate("referenceDesktop.openPanel('upload')")
    page.evaluate("unifiedReports.openSource('/fixture/a.xlsx')")
    page.evaluate("""() => { for (const [id,value] of [['importFormat','legacy'],['importType','day'],['importWeek','2024-01-06']]) {
       const field=document.getElementById(id);field.value=value;field.dispatchEvent(new Event('change'));
    }}""")
    picker = page.locator("#f32ImportSource")
    inspect = page.locator("#inspectFile")
    expect(inspect).to_be_disabled()
    expect(page.locator("#f32SourceHint")).to_have_text("Выберите источник отчёта")
    expect(inspect).to_have_accessible_description("Проверка доступна после выбора источника отчёта.")
    expect(picker).to_have_accessible_name("Источник отчёта")
    expect(picker.get_by_role("radio")).to_have_count(2)
    expect(picker.locator(":checked")).to_have_count(0)
    first_source = picker.get_by_role("radio", name="База A")
    expect(first_source).to_have_value("a")
    first_source.focus()
    first_source.press("Enter")
    inspect.dispatch_event("click")
    expect(page.locator(".upload-outcome:visible")).to_have_count(0)
    assert not page.evaluate(
        "partsFixture.calls.some(([name])=>name==='native_parts_import_preview')"
    )
    first_source.press("Space")
    expect(first_source).to_be_checked()
    first_source.press("ArrowRight")
    expect(picker.locator("input[value=b]")).to_be_checked()
    expect(picker.locator(":checked")).to_have_count(1)
    picker.locator("input[value=b]").press("ArrowLeft")
    expect(first_source).to_be_checked()
    expect(inspect).to_be_enabled()
    expect(page.locator("#uploadSelectedBook")).to_contain_text("a.xlsx")
    assert picker.bounding_box()["y"] < page.locator("#importType").bounding_box()["y"]
    assert inspect.evaluate("""button => {
        const previous = [...button.parentElement.children].filter(
            e => e !== button && e.offsetHeight
        ).at(-1);
        return button.getBoundingClientRect().top - previous.getBoundingClientRect().bottom >= 10;
    }""")
    page.evaluate("partsFixture.conflict=true")
    page.locator("#inspectFile").click()
    expect(page.locator("#unifiedImportStatus")).to_contain_text("без источника")
    expect(page.locator("#saveImport")).to_be_disabled()
    expect(
        page.get_by_role("heading", name="За эту дату уже есть отчёт")
    ).to_be_focused()
    expect(page.get_by_text("Прежний отчёт сохранится.", exact=False)).to_be_visible()
    page.get_by_role("button", name="Отменить загрузку", exact=True).click()
    expect(page.locator("#unifiedUploadList")).to_be_focused()
    assert not page.evaluate(
        "partsFixture.calls.some(([name])=>name==='native_parts_import_apply')"
    )
    page.locator("#unifiedUploadImport").click()
    page.locator("#inspectFile").click()
    expect(page.locator("#unifiedImportStatus")).to_contain_text("без источника")
    select_copy = page.get_by_role(
        "button", name="Выбрать копию без этой даты", exact=True
    )
    page.evaluate("partsFixture.selectedPath='/fixture/copy-with-conflict.xlsx'")
    select_copy.click()
    expect(
        page.get_by_text("copy-with-conflict.xlsx", exact=True).first
    ).to_be_visible()
    page.locator("#importWeek").evaluate(
        "field=>{field.value='2024-01-06';field.dispatchEvent(new Event('change'));}"
    )
    for source in ("a", "b"):
        picker.locator(f'input[value="{source}"]').check()
        page.locator("#inspectFile").click()
        expect(page.locator("#unifiedImportStatus")).to_contain_text("без источника")
        expect(page.locator("#saveImport")).to_be_disabled()
    assert not page.evaluate(
        "partsFixture.calls.some(([name])=>name==='native_parts_import_apply')"
    )
    page.evaluate("partsFixture.selectedPath='/fixture/rest.xlsx'")
    select_copy.click()
    expect(page.get_by_text("rest.xlsx", exact=True).first).to_be_visible()
    expect(page.locator("#saveImport")).to_be_disabled()
    picker.locator("input[value=a]").check()
    page.locator("#importWeek").evaluate(
        "field=>{field.value='2024-01-07';field.dispatchEvent(new Event('change'));}"
    )
    page.locator("#inspectFile").click()
    expect(page.locator("#importPreview")).to_contain_text("190,00")
    actions = page.locator("#uploadConfirmation .upload-review-actions button")
    expect(actions).to_have_text(["Изменить параметры импорта", "Сохранить в общую базу"])
    expect(page.locator("#uploadToConfirmation")).to_have_count(0)
    note = page.locator("#uploadConfirmationNote")
    expect(note).to_contain_text("База назначения: Общая база · /fixture/team")
    expect(note).to_contain_text("Источник отчёта: База A")
    expect(page.locator("#importPreview")).to_contain_text("07.01.2024")
    expect(page.locator("#importPreview")).to_contain_text("База A")
    expect(page.locator("#importPreview")).to_contain_text("Снятая работа")
    expect(page.locator("#importPreview")).to_contain_text("Вклады других источников сохранятся.")
    expect_import_heading(page, "Excel проверен")
    picker.locator("input[value=b]").check()
    expect(page.locator("#saveImport")).to_be_disabled()
    picker.locator("input[value=a]").check()
    page.locator("#inspectFile").click()
    page.locator("#saveImport").click()
    expect(page.locator("#f32ImportOtherSource")).to_be_focused()
    expect(page.locator("#importConsentError")).to_be_in_viewport()
    page.locator("#f32ImportOtherSource").check()
    page.locator("#saveImport").click()
    expect(page.locator("#replaceExisting")).to_be_focused()
    page.locator("#replaceExisting").check()
    page.locator("#saveImport").click()
    answer_parts_import(page, accept=False)
    expect(page.locator("#unifiedImportStatus")).to_have_text("Сохранение отменено.")
    assert not page.evaluate(
        "partsFixture.calls.some(([name])=>name==='native_parts_import_apply')"
    )
    expect(page.locator("#importReviewHeading")).to_be_focused()
    expect(page.locator("#f32ImportOtherSource")).not_to_be_checked()
    page.locator("#f32ImportOtherSource").check()
    page.locator("#saveImport").click()
    answer_parts_import(page, accept=True)
    page.wait_for_function(
        "partsFixture.calls.some(([name])=>name==='native_parts_import_apply')"
    )
    request = page.evaluate(
        "partsFixture.calls.find(([name])=>name==='native_parts_import_apply')[1]"
    )
    assert request["source"] == "/fixture/rest.xlsx"
    assert request["options"]["options"]["start"] == "2024-01-07"
    assert request["sourceId"] == "a" and request["reviewToken"] == "f" * 128
    assert (
        request["confirmation"]["replacePart"]
        and request["confirmation"]["acceptOtherSource"]
    )

    expect(page.get_by_role("heading", name="Отчёты сохранены")).to_be_visible()
    page.evaluate("unifiedReports.openSource('/fixture/wide-invalid.xlsx')")
    expect(page.get_by_text("wide-invalid.xlsx", exact=True).first).to_be_visible()
    page.locator('#importLayoutChoices [data-layout="daily-wide"]').click()
    picker.locator("input[value=b]").check()
    page.locator("#inspectFile").click()
    expect_import_heading(page, "Файл требует исправления")
    expect(page.locator("#unifiedWideManual")).to_have_attribute("open", "")
    expect(select_copy).to_have_count(0)

    page.evaluate("unifiedReports.openSource('/fixture/wide-conflict.xlsx')")
    expect(page.get_by_text("wide-conflict.xlsx", exact=True).first).to_be_visible()
    page.locator("#inspectFile").click()
    expect(
        page.get_by_role("heading", name="За эту дату уже есть отчёт")
    ).to_be_focused()
    expect(page.locator("#saveImport")).to_be_disabled()
    page.get_by_role("button", name="Отменить загрузку", exact=True).click()
    expect(page.locator("#unifiedUploadList")).to_be_focused()
    page.locator("#unifiedUploadImport").click()
    page.locator("#inspectFile").click()
    page.evaluate("partsFixture.selectedPath='/fixture/wide-rest.xlsx'")
    select_copy.click()
    expect(page.get_by_text("wide-rest.xlsx", exact=True).first).to_be_visible()
    expect(page.locator("#saveImport")).to_be_disabled()
    page.locator("#inspectFile").click()
    expect(page.locator("#importPreview")).to_contain_text("07.01.2024")
    assert (
        page.evaluate(
            "partsFixture.calls.filter(([name])=>name==='native_parts_import_apply').length"
        )
        == 1
    )
    last_preview = page.evaluate(
        "partsFixture.calls.filter(([name])=>name==='native_parts_import_preview').at(-1)[1]"
    )
    assert last_preview["options"]["kind"] == "wide" and last_preview["sourceId"] == "b"

    page.evaluate("unifiedReports.openSource('/fixture/wide-conflict.xlsx')")
    expect(page.get_by_text("wide-conflict.xlsx", exact=True).first).to_be_visible()
    picker.locator("input[value=a]").check()
    page.locator("#inspectFile").click()
    page.get_by_role("button", name="Проверить замену за этот день").click()
    expect(page.locator("#importPreview")).to_contain_text(
        "Прежний итог: — (известная сумма: 160,00, данные неполные). "
        "Итог после замены: — (известная сумма: 100,00, данные неполные)."
    )
    expect(page.locator("#importPreview")).to_contain_text(
        "Источник «Собственные работы» пока отсутствует."
    )
    save = page.locator("#saveImport")
    save.click()
    expect(page.locator("#unifiedImportStatus")).to_contain_text(
        "Укажите, сохранять ли копию"
    )
    expect(page.get_by_role("radio", name="С проверенной копией")).to_be_focused()
    page.get_by_role("radio", name="С проверенной копией").check()
    save.click()
    expect(page.locator("#unifiedImportStatus")).to_have_text("Сохранение отменено.")
    assert page.evaluate("partsFixture.backupPickers") == 1
    page.evaluate("partsFixture.backupDestination='/fixture/before.sqlite3'")
    save.click()
    confirmation = answer_parts_import(page, accept=False)
    expect(page.locator("#unifiedImportStatus")).to_have_text("Сохранение отменено.")
    assert "записана и проверена копия /fixture/before.sqlite3" in confirmation

    page.get_by_role("radio", name="Без копии", exact=False).check()
    save.click()
    confirmation = answer_parts_import(page, accept=False)
    expect(page.locator("#unifiedImportStatus")).to_have_text("Сохранение отменено.")
    assert "Восстановление прежнего отчёта не гарантировано." in confirmation
    assert (
        "прежний итог — (известная сумма: 160,00, данные неполные), "
        "новый итог — (известная сумма: 100,00, данные неполные)"
    ) in confirmation
    assert "Источник «Собственные работы» пока отсутствует." in confirmation
    assert (
        page.evaluate(
            "partsFixture.calls.filter(([name])=>name==='native_parts_import_apply').length"
        )
        == 1
    )
    save.click()
    answer_parts_import(page, accept=True)
    page.wait_for_function(
        "partsFixture.calls.filter(([name])=>name==='native_parts_import_apply').length===2"
    )
    replacement = page.evaluate(
        "partsFixture.calls.filter(([name])=>name==='native_parts_import_apply').at(-1)[1]"
    )
    assert (
        replacement["legacyChoice"] == {"kind": "without_backup"}
        and replacement["reviewToken"] == "e" * 128
    )
    assert page.evaluate("partsFixture.backupPickers") == 2
    expect(page.get_by_role("heading", name="Отчёты сохранены")).to_be_visible()
    print(
        "Prepared Chromium: legacy and wide day conflicts, replacement totals, optional copy, cancellation and confirmation passed"
    )

    # A separate checkout can offer the same IDs. Exercise delayed and failed
    # source reads before dispatching the first preview on this synthetic page.
    retry_page = browser.new_page(viewport={"width": 720, "height": 530})
    retry_page.route("https://desktop.local.test/**", serve)
    retry_page.add_init_script(fixture + "\n" + extra)
    retry_page.goto("https://desktop.local.test/")
    retry_page.wait_for_function("window.appReady")
    retry_page.evaluate("referenceDesktop.openPanel('upload')")
    retry_page.evaluate("""() => {
        const invoke = __TAURI__.core.invoke;
        window.loads = 0;
        window.hold = {};
        __TAURI__.core.invoke = async (name, args) => {
            if (name === 'native_parts_import_sources') {
                loads++;
                if (loads === 1) return new Promise(resolve => hold.release = resolve);
                if (loads === 2) throw Error('offline');
                if (loads === 3) return [
                    {id:'a',name:'Подрядчик'}, {id:'b',name:'Собственные работы'},
                    {id:'another-id',name:'Длинное название подразделения для проверки переноса текста'}
                ];
            }
            if (name === 'native_parts_import_apply' || name === 'native_parts_import_preview') {
                hold[name] = (hold[name] || 0) + 1;
                if (hold[name] === 1) await new Promise(resolve => hold[name+'Done'] = resolve);
            }
            return invoke(name, args);
        };
    }""")
    retry_page.evaluate("unifiedReports.openSource('/fixture/day.xlsx')")
    retry_page.locator("#importType").select_option("day")
    retry_page.locator('#importLayoutChoices [data-layout="legacy"]').click()
    retry_page.evaluate("""() => {
        const date = document.getElementById('importWeek');
        date.value='2024-01-07';date.dispatchEvent(new Event('change'));
    }""")
    check = retry_page.locator("#inspectFile")
    hint = retry_page.locator("#f32SourceHint")
    choices = retry_page.locator("#f32ImportSource")
    retry = retry_page.get_by_role("button", name="Повторить загрузку источников")
    expect(hint).to_contain_text("Загружаем")
    expect(check).to_be_disabled()
    retry_page.evaluate("hold.release([])")
    expect(hint).to_contain_text("нет доступных")
    expect(check).to_be_disabled()
    retry.click()
    expect(hint).to_contain_text("Не удалось загрузить")
    expect(hint).to_contain_text("offline")
    expect(check).to_be_disabled()
    expect(retry_page.locator(".upload-outcome:visible")).to_have_count(0)
    retry.click()
    expect(choices.get_by_role("radio")).to_have_count(3)
    expect(choices.locator("input:checked")).to_have_count(0)
    expect(check).to_be_disabled()
    choices.get_by_role("radio", name="Длинное название", exact=False).check()
    expect(choices.locator("input:checked")).to_have_value("another-id")
    choices.locator("input[value=b]").check()
    expect(check).to_be_enabled()
    assert retry_page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert retry_page.locator("#importLayoutChoices button").evaluate_all("""buttons =>
        buttons.every(b => b.querySelector(".upload-layout-diagram").getBoundingClientRect().top
            >= b.firstElementChild.getBoundingClientRect().bottom)
    """)
    check.click()
    check.dispatch_event("click")
    activity = retry_page.locator("#appActivity")
    expect(activity).to_contain_text("Проверяем Excel")
    expect(activity).to_be_in_viewport()
    expect(check).to_have_attribute("data-operation-hint", "Проверяем Excel…")
    expect(retry_page.locator("#inspectFile + .operation-hint")).to_have_count(0)
    assert retry_page.evaluate("hold.native_parts_import_preview") == 1
    retry_page.evaluate("hold.native_parts_import_previewDone()")
    expect_import_heading(retry_page, "Excel проверен")
    retry_page.locator("#replaceExisting").check()
    retry_page.locator("#f32ImportOtherSource").check()
    write = retry_page.locator("#saveImport")
    write.click()
    answer_parts_import(retry_page, accept=True)
    write.dispatch_event("click")
    expect(write).to_have_text("Сохраняем отчёты…")
    expect(activity).to_contain_text("Импортируем отчёты Excel")
    expect(activity).to_be_in_viewport()
    expect(retry_page.locator("#inspectFile[data-operation-hint]")).to_have_count(0)
    expect(write).to_have_attribute("data-operation-hint", "Проверяем и сохраняем отчёты…")
    expect(retry_page.locator("#saveImport + .operation-hint")).to_have_count(0)
    assert retry_page.evaluate("hold.native_parts_import_apply") == 1
    retry_page.evaluate("hold.native_parts_import_applyDone()")
    expect(retry_page.get_by_role("heading", name="Отчёты сохранены")).to_be_visible()
    expect(activity).to_be_hidden()
    expect(retry_page.locator("[data-operation-hint]")).to_have_count(0)
    assert retry_page.evaluate("""partsFixture.calls
        .filter(([cmd])=>cmd==='native_parts_import_apply')
        .map(([,args])=>[args.sourceId, args.source])""") == [["b", "/fixture/day.xlsx"]]
    retry_page.close()

    local = browser.new_page(viewport={"width": 1360, "height": 900})
    local.route("https://desktop.local.test/**", serve)
    local.add_init_script(
        fixture
        + "\n"
        + extra
        + """
      Object.assign(partsFixture, {
        mode:'personal', personal_excel:true, report_parts:false,
        folder:null, generation:null, workspace_token:'personal', conflict:true
      });
    """
    )
    local.goto("https://desktop.local.test/")
    local.wait_for_function("window.appReady")
    local.evaluate("referenceDesktop.openPanel('upload')")
    local.evaluate("unifiedReports.openSource('/fixture/a.xlsx')")
    local.evaluate("""() => { for (const [id,value] of [['importFormat','legacy'],['importType','day'],['importWeek','2024-01-06']]) {
       const field=document.getElementById(id);field.value=value;field.dispatchEvent(new Event('change'));
    }}""")
    local.locator("#f32ImportSource input[value=a]").check()
    local.locator("#inspectFile").click()
    local.get_by_role("button", name="Проверить замену за этот день").click()
    expect(
        local.get_by_role("heading", name="Замена отчёта без источника за 06.01.2024")
    ).to_be_visible()
    local.get_by_role("radio", name="Без копии", exact=False).check()
    local.locator("#saveImport").click()
    confirmation = answer_parts_import(local, accept=False)
    expect(local.locator("#unifiedImportStatus")).to_have_text("Сохранение отменено.")
    assert "в личную базу" in confirmation
    assert "Восстановление прежнего отчёта не гарантировано." in confirmation
    assert not local.evaluate(
        "partsFixture.calls.some(([cmd])=>cmd==='native_parts_import_apply')"
    )
    local.get_by_role("radio", name="С проверенной копией").check()
    local.evaluate("partsFixture.backupDestination='/fixture/before.sqlite3'")
    local.locator("#saveImport").click()
    answer_parts_import(local, accept=True)
    local.wait_for_function(
        "partsFixture.calls.some(([cmd])=>cmd==='native_parts_import_apply')"
    )
    request = local.evaluate(
        "partsFixture.calls.find(([cmd])=>cmd==='native_parts_import_apply')[1]"
    )
    assert request["workspaceToken"] == "personal" and request["sourceId"] == "a"
    assert request["reviewToken"] == "e" * 128
    assert request["legacyChoice"] == {
        "kind": "with_backup",
        "destination": "/fixture/before.sqlite3",
    }
    print(
        "Prepared Chromium: the personal day requires separate consent and sends the verified choice through the existing IPC"
    )

    panel = browser.new_page(viewport={"width": 1360, "height": 900})
    panel.route("https://desktop.local.test/**", serve)
    panel.add_init_script(
        fixture
        + "\n"
        + extra
        + """
      Object.assign(partsFixture, {
        mode:'personal', personal_switch_available:true, personal_excel:false, report_parts:false,
        folder:null, generation:null, workspace_token:'personal-v4', switchAccepted:false,
        switchStatus:{schema:4,pendingVersion:null,targetSchema:null,canCancel:false}
      });
      const beforeSwitch = window.__TAURI__.core.invoke;
      window.__TAURI__.core.invoke = (cmd,args) => {
        if(cmd!=='native_personal_switch_settings')return beforeSwitch(cmd,args);
        partsFixture.calls.push([cmd,args]);
        if(['prepare','restore_v6'].includes(args.action) && partsFixture.switchAccepted)
          Object.assign(partsFixture.switchStatus,{pendingVersion:2,targetSchema:6,canCancel:true});
        if(args.action==='cancel')
          Object.assign(partsFixture.switchStatus,{pendingVersion:null,targetSchema:null,canCancel:false});
        return Promise.resolve({...partsFixture.switchStatus});
      };
    """
    )
    panel.goto("https://desktop.local.test/")
    panel.wait_for_function("window.appReady")
    panel.evaluate("referenceDesktop.openPanel('databases')")
    activation = panel.get_by_role("button", name="Проверить копию и перейти на v6…")
    expect(activation).to_be_visible()
    activation.click()
    notice = panel.locator("#databaseRestoreStatus")
    expect(notice).to_contain_text("Переключение не подтверждено")
    panel.evaluate("partsFixture.switchAccepted=true")
    activation.click()
    expect(notice).to_contain_text("v6 будет открыта после перезапуска")
    panel.get_by_role("button", name="Отменить переключение базы").click()
    expect(activation).to_be_visible()
    requests = panel.evaluate(
        "partsFixture.calls.filter(([cmd])=>cmd==='native_personal_switch_settings').map(([,args])=>args)"
    )
    assert [
        request["action"] for request in requests if request["action"] != "status"
    ] == ["prepare", "prepare", "cancel"]
    assert all(
        request["workspaceToken"] == "personal-v4"
        and isinstance(request["revision"], int)
        for request in requests
    )
    print(
        "Prepared Chromium: the ordinary personal panel uses the captured profile and offers clean cancellation"
    )
    panel.evaluate(
        "partsFixture.selectedPath='/fixture/.analiz-personal-saved-v6.sqlite3'"
    )
    reopen = panel.get_by_role("button", name="Открыть сохранённую v6…", exact=True)
    expect(reopen).to_be_visible()
    reopen.click()
    expect(notice).to_contain_text("v6 будет открыта после перезапуска")
    prepared = panel.evaluate(
        "partsFixture.calls.filter(([,args])=>args.action==='restore_v6').at(-1)[1]"
    )
    assert (
        prepared["workspaceToken"] == "personal-v4"
        and prepared["archive"] == "/fixture/.analiz-personal-saved-v6.sqlite3"
    )
    panel.get_by_role("button", name="Отменить переключение базы").click()
    expect(reopen).to_be_visible()
    print(
        "Prepared Chromium: the ordinary personal panel selects a retained v6 and cancels the scheduled switch"
    )

    local.evaluate("""() => {
      const invoke=window.__TAURI__.core.invoke;
      window.__TAURI__.core.invoke=(name,args)=>{
        if(name!=='unified_clear_reports')return invoke(name,args);
        partsFixture.calls.push([name,args]);
        return Promise.resolve({revision:fixture.revision,deleted:30});
      };
    }""")
    local.evaluate("referenceDesktop.openPanel('databases')")
    clear = local.get_by_role("button", name="Удалить все отчёты…")
    clear.click()
    confirmation = local.locator("#clearReportsDialog")
    expect(confirmation).to_contain_text("У составных дней будут удалены все части")
    expect(confirmation).to_contain_text(
        "Отчёты метрик и исходные файлы Excel сохранятся"
    )
    confirmation.get_by_role("button", name="Отмена", exact=True).click()
    assert not local.evaluate(
        "partsFixture.calls.some(([name])=>name==='unified_clear_reports')"
    )
    clear.click()
    confirmation.get_by_role("button", name="Удалить отчёты", exact=True).click()
    local.wait_for_function(
        "partsFixture.calls.some(([name])=>name==='unified_clear_reports')"
    )
    clear_request = local.evaluate(
        "partsFixture.calls.find(([name])=>name==='unified_clear_reports')[1]"
    )
    assert clear_request["workspaceToken"] == "personal"
    assert clear_request["revision"] == local.evaluate("fixture.revision")
    print(
        "Prepared Chromium: personal clear shows the exact scope, cancels cleanly and targets the active profile"
    )

    shared = browser.new_page(viewport={"width": 1360, "height": 900})
    shared.route("https://desktop.local.test/**", serve)
    shared.add_init_script(
        fixture
        + "\n"
        + extra
        + """
      Object.assign(partsFixture, {report_parts:false, shared_parts_activation_smoke:true, retention_limit:3, checks:0, confirm:false});
      const baseInvoke = window.__TAURI__.core.invoke;
      window.__TAURI__.core.invoke = (cmd,args) => {
        if(cmd==='shared_workspace_parts_activation_preview'){
          partsFixture.checks++;
          return Promise.resolve({
            folder:partsFixture.folder,generation:2,revision:partsFixture.checks===3?8:7,digest:'a'.repeat(64)
          });
        }
        if(cmd==='shared_workspace_return_to_v4'){
          partsFixture.calls.push([cmd,args]);
          return Promise.resolve({folder:'/fixture/returned-v4',v6Backup:'/fixture/latest-v6.sqlite3'});
        }
        if(cmd==='shared_workspace_parts_activation_apply'){
          partsFixture.calls.push([cmd,args]);
          Object.assign(partsFixture,{generation:3,report_parts:true,workspace_token:'activated'});
          return Promise.resolve({status:{...partsFixture},backupPath:'/fixture/legacy.sqlite3'});
        }
        return baseInvoke(cmd,args);
      };
    """
    )
    shared.goto("https://desktop.local.test/")
    shared.wait_for_function("window.appReady")
    shared.evaluate("referenceDesktop.openPanel('databases')")
    shared_activate = shared.get_by_role(
        "button", name="Включить источники отчётов", exact=True
    )
    expect(shared_activate).to_be_visible()
    shared_activate.click()
    expect(shared_activate).to_be_enabled()
    assert "закрыли старые сеансы" in shared.evaluate("partsFixture.confirmText")
    assert not shared.evaluate(
        'partsFixture.calls.some(([cmd])=>cmd==="shared_workspace_parts_activation_apply")'
    )
    shared.evaluate("partsFixture.confirm=true")
    shared_activate.click()
    expect(shared.locator("#sharedWorkspaceMessage")).to_contain_text(
        "Повторите подтверждение"
    )
    assert not shared.evaluate(
        'partsFixture.calls.some(([cmd])=>cmd==="shared_workspace_parts_activation_apply")'
    )
    shared_activate.click()
    expect(shared.locator("#sharedPartsActivationBackup")).to_contain_text(
        "/fixture/legacy.sqlite3"
    )
    shared.get_by_role(
        "button", name="Восстановить v4 в новой общей папке…", exact=True
    ).click()
    expect(shared.locator("#sharedWorkspaceMessage")).to_contain_text(
        "/fixture/returned-v4"
    )
    assert shared.evaluate("sharedWorkspace.state.folder") == "/fixture/team"
    expect(shared_activate).to_be_hidden()
    assert (
        shared.evaluate(
            'partsFixture.calls.filter(([cmd])=>cmd==="shared_workspace_parts_activation_apply").length'
        )
        == 1
    )
    print(
        "Prepared Chromium: shared activation cancels, rejects a stale review, and displays the verified reserve"
    )

    # A local hint is a reminder only. Reload the actual prepared renderer
    # in the same browser profile and observe every synthetic folder request.
    folder = browser.new_page(viewport={"width": 720, "height": 900})
    folder.route("https://desktop.local.test/**", serve)
    folder.add_init_script(fixture + "\n" + extra + r"""
    Object.assign(partsFixture,{parts_only:true,parts_folder_available:true,daily_source_filters:true});
    const invokeFolder=window.__TAURI__.core.invoke;
    window.folderCalls=[];
    window.__TAURI__.core.invoke=async (cmd,args={})=>{
      folderCalls.push([cmd,args]);
      if(cmd==='list_excel')return {folder:null,revision:fixture.revision,files:[],rules:{}};
      if(cmd==='native_import_folder_context')
        return {folder:'/fixture',name:'day.xlsx',nativeSignature:'sig',revision:fixture.revision,rule:null};
      if(cmd==='native_parts_watch')
        return {folder:'/fixture',files:[{name:'day.xlsx',label:'Подрядчик',state:null}],enabled:false};
      return invokeFolder(cmd,args);
    };
    """)

    def reopen_import():
        folder.goto("https://desktop.local.test/")
        folder.wait_for_function("window.appReady && window.nativeFolderAutoImport && window.sharedWorkspace.state")
        folder.evaluate("referenceDesktop.openPanel('upload')")
        folder.locator("#uploadSourceFolder").click()
        expect(folder.locator("#sourceAutoImport")).to_be_disabled()
        expect(folder.locator("#f32ImportSource :checked")).to_have_count(0)
        assert not folder.evaluate("""folderCalls.some(([cmd,args])=>
          ['native_parts_watch','native_import_sheets','native_parts_import_preview','native_parts_import_apply'].includes(cmd)||
          cmd==='list_excel'&&args.background)""")

    reopen_import()
    hint = folder.locator("#folderHint")
    for remember in (False, True):
        expect(hint).to_be_hidden()
        folder.evaluate("unifiedReports.openSource('/fixture/day.xlsx')")
        folder.locator('#importLayoutChoices [data-layout="daily-wide"]').click()
        folder.locator("#importType").select_option("day")
        folder.locator("#f32ImportSource input").first.check()
        folder.locator("#inspectFile").click()
        choice = folder.locator("#rememberFolderHint")
        expect(choice).to_be_visible()
        expect(choice).not_to_be_checked()
        if remember:
            choice.press("Space")
        folder.locator("#saveDailyFolderRule").press("Enter")
        expect(folder.locator("#unifiedImportStatus")).to_contain_text("Правило действует")
        assert folder.evaluate("""folderCalls.filter(([cmd])=>cmd==='native_parts_watch')
            .map(([cmd,args])=>args.action.kind)""") == ["register"]
        expect(folder.locator("#sourceAutoImport")).not_to_be_checked()
        reopen_import()
    expect(hint).to_contain_text("day.xlsx")
    folder.locator("#forgetFolderHint").press("Enter")
    reopen_import()
    expect(hint).to_be_hidden()
    folder.close()
    print("Prepared Chromium: optional local reminder, manual binding and forget after reload passed")
