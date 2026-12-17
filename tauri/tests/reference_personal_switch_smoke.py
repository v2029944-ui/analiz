"""Installed personal v2 check using only a fresh, confirmed Windows CI profile."""

import json
import secrets
import sqlite3
from contextlib import closing
from hashlib import sha256
from pathlib import Path
from typing import NamedTuple

from playwright.sync_api import expect
from reference_personal_excel import (
    check_personal_excel,
    confirm_excel,
    review_excel,
    saved_parts,
)
from reference_personal_source_rename import NAME, check_personal_source_rename
from reference_personal_updater import (
    PACKAGE_PATH,
    PENDING_ERROR,
    assert_package_received,
    finish_installer,
    invoke_installer,
    start_installer,
    updater_fixture,
    updater_resource,
)

MARKER = ".analiz-ci-personal-v2"
AUTOIMPORT_WARNING = "Автоимпорт из папки Excel будет недоступен. Сохранённые правила и данные останутся."
ACTIVATE = (
    f"Подтвердить диагностический переход личной базы на v6? {AUTOIMPORT_WARNING}"
)
ROLLBACK = "Подтвердить диагностический возврат личной базы к v4?"
SETTINGS_ACTIVATE = (
    "Копии проверены. Перейти на личную v6 при следующем запуске? Исходная v4 будет сохранена отдельно. "
    f"{AUTOIMPORT_WARNING}"
)
SETTINGS_ROLLBACK = "Копии проверены. Вернуть личную базу к v4 при следующем запуске? Текущая v6 будет сохранена отдельно."
V4_LABEL = "Синтетическая личная v4"
V6_LABEL = "Изменённые настройки личной v6"


def require_fixture_file(path, profile):
    # Check the leaf and the resolved directory before opening any SQLite file.
    # A hard link is also forbidden, including links to another test profile.
    path = Path(path)
    if (
        path.is_symlink()
        or getattr(path, "is_junction", lambda: False)()
        or not path.is_file()
        or path.stat().st_nlink != 1
        or path.resolve(strict=True).parent != profile.resolve(strict=True)
    ):
        raise AssertionError(f"Not an independent personal v2 fixture file: {path}")
    return path.resolve(strict=True)


def snapshot(path, profile):
    path = require_fixture_file(path, profile)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        schema = db.execute("PRAGMA user_version").fetchone()[0]
        revision = db.execute(
            "SELECT revision FROM storage_revision WHERE singleton=1"
        ).fetchone()[0]
        row = db.execute("SELECT json FROM kv WHERE name='settings'").fetchone()
    return schema, revision, json.loads(row[0]) if row else None


def verified_sources(path, profile):
    path = require_fixture_file(path, profile)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        assert db.execute("PRAGMA quick_check").fetchall() == [("ok",)]
        sources = db.execute(
            "SELECT slot,id,name FROM report_data_sources ORDER BY slot"
        ).fetchall()
    assert [slot for slot, _, _ in sources] == [1, 2]
    assert len({source_id for _, source_id, _ in sources}) == 2
    return sources


def reviewed_rollback_files(profile, request, nonce):
    candidate = request["incoming_file"]
    prefix = ".analiz-personal-candidate-"
    assert candidate.startswith(prefix) and candidate.endswith(
        f"-diag-r-{nonce}.sqlite3"
    ), request
    suffix = candidate.removeprefix(prefix)
    assert request["retained_file"] == f".analiz-personal-saved-{suffix}", request
    return (
        require_fixture_file(profile / candidate, profile),
        require_fixture_file(profile / f".analiz-personal-reviewed-{suffix}", profile),
    )


def stored_period_rows(path, profile):
    path = require_fixture_file(path, profile)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        assert db.execute("PRAGMA quick_check").fetchall() == [("ok",)]
        return db.execute("""SELECT r.report_type,r.period_start,r.period_end,x.amount,x.work
            FROM reports r JOIN report_rows x ON x.report_id=r.id
            WHERE r.report_type IN ('week','month') ORDER BY r.period_start,x.row_index""").fetchall()


def set_fixture_label(profile, initial_orgs, schema, label):
    # This settings edit runs only after the disposable application exits.
    # The existing SQLite triggers handle it.
    path = require_fixture_file(profile / "reports.sqlite3", profile)
    actual_schema, revision, settings = snapshot(path, profile)
    assert actual_schema == schema
    if settings is None:
        assert schema == 4
        settings = {"orgNames": list(initial_orgs), "groups": [], "catalog": []}
    settings["orgNames"][1] = label
    with closing(sqlite3.connect(path.as_uri() + "?mode=rw", uri=True)) as db, db:
        db.execute(
            "INSERT INTO kv(name,json) VALUES('settings',?) ON CONFLICT(name) DO UPDATE SET json=excluded.json",
            (json.dumps(settings, ensure_ascii=False),),
        )
    assert snapshot(path, profile) == (schema, revision + 1, settings)
    return settings


def ipc(page, operation):
    return page.evaluate(
        'operation => window.__TAURI__.core.invoke("smoke_personal_v2", '
        "{operation, workspaceToken: window.sharedWorkspace.state.workspace_token})",
        operation,
    )


def confirm_in_card(page, confirmations, pending, prompt, accept):
    # The test inserts its own control into the installed card; the shipping
    # card, bridge, and native dialogs are not replaced.
    trigger = page.locator("#smokePersonalV2Confirm")
    if not trigger.count():
        page.evaluate("""() => {
          const button = document.createElement('button');
          button.id = 'smokePersonalV2Confirm';
          button.type = 'button';
          button.textContent = 'Подтвердить тестовый переход';
          button.addEventListener('click', async () => {
            button.dataset.result = 'pending';
            try {
              button.dataset.result = String(await window.__TAURI__.core.invoke('smoke_personal_v2', {
                operation:'confirm', workspaceToken:window.sharedWorkspace.state.workspace_token}));
            } catch (error) {
              button.dataset.result = 'error';
              button.textContent = String(error);
            }
          });
          document.querySelector('#importBackup').closest('section').append(button);
        }""")
    expect(trigger).to_be_visible()
    revision = confirmations.revision()
    trigger.click()
    dialog, owner = confirmations.find_dialog(prompt)
    assert not pending.exists() and confirmations.revision() == revision
    confirmations.answer(dialog, owner, prompt, 1 if accept else 2)
    expect(trigger).not_to_have_attribute("data-result", "pending")
    assert trigger.get_attribute("data-result") == str(accept).lower(), (
        trigger.text_content()
    )


def confirm_settings_switch(page, confirmations, pending, prompt, accepted, target):
    trigger = page.locator("#preparePersonalSwitch")
    expect(trigger).to_be_visible()
    revision = confirmations.revision()
    trigger.click()
    answer_settings_switch(
        page, confirmations, pending, prompt, accepted, target, revision
    )


def answer_settings_switch(
    page, confirmations, pending, prompt, accepted, target, revision
):
    dialog, owner = confirmations.find_dialog(prompt)
    assert not pending.exists() and confirmations.revision() == revision
    confirmations.answer(dialog, owner, prompt, 1 if accepted else 2)
    status = page.locator("#databaseRestoreStatus")
    if accepted:
        expect(status).to_contain_text(f"v{target} будет открыта после перезапуска")
        expect(page.locator("#cancelDatabaseRestore")).to_have_text(
            "Отменить переключение базы"
        )
        assert pending.exists()
    else:
        expect(status).to_contain_text("Переключение не подтверждено")
        expect(page.locator("#cancelDatabaseRestore")).to_be_hidden()
        assert not pending.exists()
    assert confirmations.revision() == revision


def _check_occupied_archives(page, old_archives):
    trigger = page.locator("#preparePersonalSwitch")
    status = page.locator("#databaseRestoreStatus")
    occupied = {
        path.stem.rsplit("-diag-a-", 1)[1]
        for path in old_archives
        if path.name.startswith(".analiz-personal-reviewed-")
        and "-diag-a-" in path.stem
    }
    # The restart resets the diagnostic counter. Preserve all earlier reservations.
    for nonce in range(len(occupied)):
        if str(nonce) not in occupied:
            break
        trigger.click()
        expect(status).to_contain_text("Файл назначения уже существует")
        expect(trigger).to_be_enabled()


class _RollbackProfile:
    def __init__(self, workspace):
        self.profile = workspace / "personal-v2"
        self.token = (self.profile / MARKER).read_text(encoding="ascii")
        self.database = self.profile / "reports.sqlite3"
        self.pending = self.profile / ".analiz-restore-pending.json"
        self.title = "Проверить резервную копию SQLite"

    def archive_hashes(self):
        return {
            path: sha256(
                require_fixture_file(path, self.profile).read_bytes()
            ).hexdigest()
            for path in self.profile.glob(".analiz-personal-*.sqlite3")
        }

    def activate_again(self, page, confirmations, old_archives, second):
        _check_occupied_archives(page, old_archives)
        assert (
            not self.pending.exists()
            and snapshot(self.database, self.profile) == second
        )
        assert self.archive_hashes() == old_archives
        confirm_settings_switch(
            page, confirmations, self.pending, SETTINGS_ACTIVATE, True, 6
        )
        activation = json.loads(self.pending.read_text(encoding="utf-8"))
        return activation

    def check_activated(self, activation, second):
        assert (
            snapshot(self.database, self.profile)[0] == 6 and not self.pending.exists()
        )
        second_v4 = require_fixture_file(
            self.profile / activation["retained_file"], self.profile
        )
        assert snapshot(second_v4, self.profile) == second
        return second_v4

    def cancel_picker(self, page, confirmations, current_v6, before_choice):
        from reference_file_dialogs import OwnedFileDialogs

        chooser = OwnedFileDialogs(confirmations)
        trigger = page.locator("#preparePersonalSwitch")
        trigger.click()
        dialog, owner = chooser.find(self.title)
        assert confirmations.revision() == current_v6[1] and not self.pending.exists()
        chooser.dismiss(dialog, owner, self.title, "cancel")
        expect(page.locator("#databaseRestoreStatus")).to_have_text(
            "Копия не выбрана. Личная база сохранена."
        )
        expect(trigger).to_be_enabled()
        assert (
            not self.pending.exists()
            and snapshot(self.database, self.profile) == current_v6
        )
        assert self.archive_hashes() == before_choice
        return chooser, trigger

    def choose_archive(self, page, confirmations, archives, current_v6, before_choice):
        chooser, trigger = self.cancel_picker(
            page, confirmations, current_v6, before_choice
        )
        original_v4, second_v4 = archives
        for archive, accept in ((original_v4, False), (second_v4, True)):
            expect(trigger).to_be_enabled()
            trigger.click()
            dialog, owner = chooser.find(self.title)
            chooser.open_file_for_preview(
                dialog, owner, self.title, archive, None, followed_by_modal=True
            )
            prompt = (
                f"Копия {archive.name} проверена. Вернуть личную базу к v4 при следующем запуске? "
                "Текущая v6 будет сохранена отдельно."
            )
            answer_settings_switch(
                page, confirmations, self.pending, prompt, accept, 4, current_v6[1]
            )
            assert snapshot(self.database, self.profile) == current_v6
            hashes = self.archive_hashes()
            assert all(hashes[path] == digest for path, digest in before_choice.items())
            if not accept:
                assert not self.pending.exists()
                before_choice = hashes
        rollback = json.loads(self.pending.read_text(encoding="utf-8"))
        return rollback, hashes

    def check_restored(self, page, original, selected, rollback, prepared, current_v6):
        original_v4, first = original
        second_v4, second = selected
        expect(page.locator("#databaseRestoreStatus")).to_contain_text("v4 возвращена")
        assert (
            not self.pending.exists()
            and snapshot(self.database, self.profile) == second
        )
        assert snapshot(original_v4, self.profile) == first
        assert snapshot(second_v4, self.profile) == second
        retained_v6 = require_fixture_file(
            self.profile / rollback["retained_file"], self.profile
        )
        assert (
            retained_v6 not in prepared
            and snapshot(retained_v6, self.profile) == current_v6
        )
        persisted = self.archive_hashes()
        assert all(persisted[path] == digest for path, digest in prepared.items())


def check_repeated_personal_rollback(
    workspace,
    installed_page,
    ready,
    navigate,
    confirmations_type,
    original_v4,
    orgs,
    report_count,
):
    files = _RollbackProfile(workspace)
    profile, database = files.profile, files.database
    token = files.token

    def settings(app):
        page, _, pid = app
        ready(page, report_count)
        navigate(page, "databases")
        return page, confirmations_type(pid, database)

    first = snapshot(original_v4, profile)
    second_label = "Вторая синтетическая личная v4"
    set_fixture_label(profile, orgs, 4, second_label)
    second = snapshot(database, profile)
    assert first[0] == second[0] == 4 and first[2] != second[2]
    old_archives = files.archive_hashes()
    assert original_v4 in old_archives

    with installed_page(data_root=profile, personal_v2_token=token) as app:
        page, confirmations = settings(app)
        activation = files.activate_again(page, confirmations, old_archives, second)

    with installed_page(data_root=profile, personal_v2_token=token) as app:
        settings(app)
        second_v4 = files.check_activated(activation, second)

    set_fixture_label(profile, orgs, 6, "Сохранённая v6 после второго включения")
    current_v6 = snapshot(database, profile)
    before_choice = files.archive_hashes()
    assert before_choice[original_v4] != before_choice[second_v4]
    assert all(before_choice[path] == digest for path, digest in old_archives.items())

    with installed_page(data_root=profile, personal_v2_token=token) as app:
        page, confirmations = settings(app)
        rollback, prepared = files.choose_archive(
            page, confirmations, (original_v4, second_v4), current_v6, before_choice
        )
        assert rollback["version"] == 2
        assert snapshot(profile / rollback["incoming_file"], profile) == second

    with installed_page(data_root=profile, personal_v2_token=token) as app:
        page, _ = settings(app)
        files.check_restored(
            page,
            (original_v4, first),
            (second_v4, second),
            rollback,
            prepared,
            current_v6,
        )
    return {
        "nativePickerCancelUnchanged": True,
        "firstV4Declined": True,
        "selectedV4Restored": second_label,
        "earlierV4Preserved": True,
        "v6RetainedSeparately": True,
        "archiveHashesPreserved": len(prepared),
    }


class _ProfileFiles(NamedTuple):
    profile: Path
    database: Path
    pending: Path


class _RollbackExpectations(NamedTuple):
    """Values that must survive the rollback and the last application restart."""

    before: tuple
    updated: tuple
    original_v4: Path
    preserved_files: dict[Path, bytes]
    sources: list[tuple]
    source_ids: tuple[str, str]
    imported: tuple


def _check_unconfirmed_profile(page, api, pending):
    from windows_smoke import assert_rejected, invoke

    refusal = page.evaluate("""async () => {
          try {
            await window.__TAURI__.core.invoke('smoke_personal_v2', {operation:'cancel',
              workspaceToken:window.sharedWorkspace.state.workspace_token});
          } catch (error) { return String(error); }
          return null;
        }""")
    assert refusal and "временного профиля Windows CI" in refusal, refusal
    status = page.evaluate("window.__TAURI__.core.invoke('shared_workspace_status')")
    assert not status.get("diagnostic_personal_excel") and not status.get(
        "diagnostic_personal_switch"
    )
    expect(page.locator("#preparePersonalSwitch")).to_be_hidden()
    assert_rejected(
        lambda: invoke(
            page,
            "smoke_personal_switch_settings",
            {
                "revision": api(page, "nativeSettingsBootstrap")["revision"],
                "action": "status",
            },
        ),
        "Unconfirmed profile exposed the settings route",
        "временного профиля windows ci",
    )
    orgs = api(page, "nativeSettingsBootstrap")["org_names"]
    assert not pending.exists()
    return orgs


def _check_settings_revision(page, files, settings_v4):
    from windows_smoke import assert_rejected, invoke

    profile, database, pending = files
    before = snapshot(database, profile)
    assert before[0] == 4 and before[2] == settings_v4
    status_args = {"revision": before[1], "action": "status"}
    assert invoke(page, "smoke_personal_switch_settings", status_args) == {
        "schema": 4,
        "pendingVersion": None,
        "targetSchema": None,
        "canCancel": False,
    }
    assert_rejected(
        lambda: invoke(
            page,
            "smoke_personal_switch_settings",
            {**status_args, "action": "prepare", "revision": before[1] - 1},
        ),
        "Settings accepted an outdated revision",
        "личная база изменилась",
    )
    assert_rejected(
        lambda: invoke(
            page,
            "smoke_personal_switch_settings",
            {**status_args, "action": "prepare", "workspaceToken": "stale"},
        ),
        "Settings accepted an outdated workspace",
        "выбранная база изменилась",
    )
    assert not pending.exists() and snapshot(database, profile) == before
    return before, status_args


def _check_legacy_cancellation(page, files, api, before, status_args):
    from windows_smoke import invoke

    profile, database, pending = files
    legacy_copy = profile / "settings-legacy-v1.sqlite3"
    assert api(page, "nativeBackupSqlite", str(legacy_copy)) == before[1]
    verification = api(page, "nativeRestorePreview", str(legacy_copy))["verification"]
    assert api(
        page, "nativeRestoreSchedule", str(legacy_copy), verification, before[1]
    )["restartRequired"]
    assert invoke(page, "smoke_personal_switch_settings", status_args) == {
        "schema": 4,
        "pendingVersion": 1,
        "targetSchema": None,
        "canCancel": False,
    }
    page.evaluate("window.unifiedUI.refreshWorkspace()")
    cancel = page.locator("#cancelDatabaseRestore")
    expect(cancel).to_have_text("Отменить запланированное восстановление")
    expect(cancel).to_be_visible()
    expect(page.locator("#preparePersonalSwitch")).to_be_hidden()
    cancel.click()
    expect(page.locator("#databaseRestoreStatus")).to_contain_text(
        "Восстановление отменено"
    )
    assert not pending.exists() and snapshot(database, profile) == before
    expect(page.locator("#preparePersonalSwitch")).to_be_visible()


def _check_updater_redirect(page, files, before):
    profile, database, pending = files
    with (
        updater_fixture() as (destination, destination_requests, _, _),
        updater_fixture(redirect_port=destination) as (port, requests, _, _),
    ):
        redirected = invoke_installer(page, updater_resource(page, port))
        assert redirected == {
            "error": "Перенаправление диагностического updater запрещено.",
            "events": [],
        }, redirected
        assert requests == [PACKAGE_PATH] and destination_requests == [], (
            requests,
            destination_requests,
        )
        assert not pending.exists() and snapshot(database, profile) == before


def _check_updater_after_cancel(
    page, files, before, rid, requests, marker_bytes, request
):
    profile, database, pending = files
    refused = invoke_installer(page, rid)
    assert refused == {"error": PENDING_ERROR, "events": []}, refused
    assert requests == [] and pending.read_bytes() == marker_bytes
    assert snapshot(database, profile) == before

    assert ipc(page, "cancel") is True
    assert not pending.exists() and snapshot(database, profile) == before
    released = invoke_installer(page, rid)
    assert released["error"] == "Диагностический имитатор установщика вызван.", released
    assert requests == [PACKAGE_PATH], requests
    assert_package_received(released)
    assert not pending.exists() and snapshot(database, profile) == before
    assert snapshot(profile / request["incoming_file"], profile)[0] == 6


def _check_pending_activation(page, files, confirmations, before, status_args):
    from windows_smoke import assert_rejected, invoke

    profile, database, pending = files
    with updater_fixture() as (port, requests, _, _):
        rid = updater_resource(page, port)
        assert requests == []
        assert ipc(page, "review_activation") is True
        confirm_in_card(page, confirmations, pending, ACTIVATE, accept=True)
        marker_bytes = require_fixture_file(pending, profile).read_bytes()
        request = json.loads(marker_bytes)
        assert request["version"] == 2 and snapshot(database, profile) == before
        assert invoke(page, "smoke_personal_switch_settings", status_args) == {
            "schema": 4,
            "pendingVersion": 2,
            "targetSchema": 6,
            "canCancel": False,
        }
        assert_rejected(
            lambda: invoke(
                page,
                "smoke_personal_switch_settings",
                {**status_args, "action": "cancel"},
            ),
            "Settings cancelled a different confirmation",
            "подтверждённого переключения этого окна",
        )
        assert pending.read_bytes() == marker_bytes
        _check_updater_after_cancel(
            page, files, before, rid, requests, marker_bytes, request
        )


def _check_blocked_install(page, files, before, requests, marker_bytes):
    profile, database, pending = files
    refused_after_download = finish_installer(page)
    assert refused_after_download["error"] == PENDING_ERROR, refused_after_download
    assert_package_received(refused_after_download)
    assert requests == [PACKAGE_PATH] and pending.read_bytes() == marker_bytes
    assert snapshot(database, profile) == before
    assert ipc(page, "cancel") is True
    assert not pending.exists() and snapshot(database, profile) == before


def _check_activation_during_download(page, files, confirmations, before):
    profile, database, pending = files
    assert ipc(page, "review_activation") is True
    with updater_fixture(hold_response=True) as (
        port,
        requests,
        request_started,
        release_response,
    ):
        rid = updater_resource(page, port)
        assert not pending.exists() and requests == []
        start_installer(page, rid, timeout=90000)
        assert request_started.wait(timeout=15), (
            "Updater did not start the loopback download"
        )
        assert requests == [PACKAGE_PATH] and not release_response.is_set()
        assert not pending.exists()

        confirm_in_card(page, confirmations, pending, ACTIVATE, accept=True)
        marker_bytes = require_fixture_file(pending, profile).read_bytes()
        assert json.loads(marker_bytes)["version"] == 2
        assert snapshot(database, profile) == before
        release_response.set()
        _check_blocked_install(page, files, before, requests, marker_bytes)


def _activate_from_settings(page, files, confirmations, before):
    from windows_smoke import assert_rejected

    profile, database, pending = files
    confirm_settings_switch(page, confirmations, pending, SETTINGS_ACTIVATE, False, 6)
    assert ipc(page, "review_activation") is True
    confirm_settings_switch(page, confirmations, pending, SETTINGS_ACTIVATE, True, 6)
    marker_bytes = require_fixture_file(pending, profile).read_bytes()
    marker = json.loads(marker_bytes)
    assert marker["version"] == 2
    cancelled_v6 = require_fixture_file(profile / marker["incoming_file"], profile)
    digest = sha256(cancelled_v6.read_bytes()).digest()
    assert_rejected(
        lambda: ipc(page, "cancel"),
        "Legacy smoke cancelled the settings confirmation",
        "подтверждённого переключения этого окна",
    )
    assert (
        pending.read_bytes() == marker_bytes and snapshot(database, profile) == before
    )
    assert sha256(cancelled_v6.read_bytes()).digest() == digest
    page.locator("#cancelDatabaseRestore").click()
    expect(page.locator("#databaseRestoreStatus")).to_contain_text(
        "Переключение отменено"
    )
    assert not pending.exists() and snapshot(database, profile) == before
    assert sha256(cancelled_v6.read_bytes()).digest() == digest
    confirm_settings_switch(page, confirmations, pending, SETTINGS_ACTIVATE, True, 6)
    activation = json.loads(
        require_fixture_file(pending, profile).read_text(encoding="utf-8")
    )
    assert activation["version"] == 2 and snapshot(database, profile) == before
    return activation


def _check_activation(page, files, api, confirmations, settings_v4):
    profile, database, pending = files
    before, status_args = _check_settings_revision(page, files, settings_v4)
    _check_legacy_cancellation(page, files, api, before, status_args)
    assert ipc(page, "review_activation") is True
    confirm_in_card(page, confirmations, pending, ACTIVATE, accept=False)
    assert not pending.exists() and snapshot(database, profile) == before
    _check_updater_redirect(page, files, before)
    _check_pending_activation(page, files, confirmations, before, status_args)
    _check_activation_during_download(page, files, confirmations, before)
    return before, _activate_from_settings(page, files, confirmations, before)


def _check_activated_database(page, files, api, settings_v4, activation, before):
    profile, database, pending = files
    assert snapshot(database, profile)[0] == 6 and not pending.exists()
    assert snapshot(database, profile)[2] == settings_v4
    assert snapshot(profile / activation["retained_file"], profile) == before
    sources = verified_sources(database, profile)
    assert "v6 открыта" in api(page, "nativeRestoreLaunchInfo")["message"]
    expect(page.locator("#databaseRestoreStatus")).to_contain_text("v6 открыта")
    return sources


def _check_reopened_import(page, files, api, sources, source_ids, imported):
    profile, database, pending = files
    a_id, b_id = source_ids
    reopened = snapshot(database, profile)
    assert reopened[0] == 6 and not pending.exists()
    assert api(page, "nativeRestoreLaunchInfo") is None
    assert verified_sources(database, profile) == sources
    assert saved_parts(database, a_id, b_id) == imported
    status = page.evaluate("window.__TAURI__.core.invoke('shared_workspace_status')")
    assert (
        status["diagnostic_personal_excel"]
        and not status["report_parts"]
        and status["generation"] is None
    )
    observed_sources = api(page, "nativePartsImportSources", status["workspace_token"])
    assert [(item["id"], item["name"]) for item in observed_sources] == [
        (source_id, name) for _, source_id, name in sources
    ]
    assert snapshot(database, profile) == reopened
    return reopened


def _preserved_rollback_files(
    profile, cancelled_rollback, activation, before, reopened, previous_sources
):
    cancelled_candidate, cancelled_reserve = reviewed_rollback_files(
        profile, cancelled_rollback, 0
    )
    original_v4 = require_fixture_file(profile / activation["retained_file"], profile)
    assert (
        snapshot(cancelled_candidate, profile)
        == snapshot(original_v4, profile)
        == before
    )
    assert snapshot(cancelled_reserve, profile) == reopened
    assert verified_sources(cancelled_reserve, profile) == previous_sources
    preserved_files = {
        path: sha256(path.read_bytes()).digest()
        for path in (cancelled_candidate, cancelled_reserve, original_v4)
    }
    return original_v4, preserved_files


def _check_reopened_settings(page, files, navigate, settings_v6, sources):
    profile, database, _ = files
    updated = snapshot(database, profile)
    assert updated[0] == 6 and updated[2] == settings_v6
    assert verified_sources(database, profile) == sources
    navigate(page, "storage")
    expect(
        page.locator("#reportPartsNames").get_by_role("textbox").first
    ).to_have_value(NAME)
    return updated


def _review_rollback_collision(page, files, confirmations, a_id, orgs, expected):
    profile, database, pending = files
    # Restoring the first A file would really change 130 back to 100.
    pending_excel = review_excel(page, confirmations, "a.xlsx", a_id, orgs)
    # The diagnostic nonce restarts at zero. Its first reviewed v6 copy
    # is still present after cancelling the previous confirmed rollback.
    page.locator("#preparePersonalSwitch").click()
    expect(page.locator("#databaseRestoreStatus")).to_contain_text(
        "Файл назначения уже существует"
    )
    assert not pending.exists() and snapshot(database, profile) == expected.updated
    assert {
        path: sha256(path.read_bytes()).digest() for path in expected.preserved_files
    } == expected.preserved_files
    return pending_excel


def _confirm_rollback(page, files, confirmations, expected):
    from reference_personal_period_apply import BATCH_STORED_ROWS, NEW_PERIODS
    from reference_personal_period_preview import ARCHIVES

    profile, database, pending = files
    a_id, b_id = expected.source_ids
    confirm_settings_switch(page, confirmations, pending, SETTINGS_ROLLBACK, True, 4)
    rollback = json.loads(
        require_fixture_file(pending, profile).read_text(encoding="utf-8")
    )
    assert rollback["version"] == 2 and snapshot(database, profile) == expected.updated
    candidate, reserve = reviewed_rollback_files(profile, rollback, 1)
    assert snapshot(candidate, profile) == expected.before
    assert snapshot(reserve, profile) == expected.updated
    assert stored_period_rows(candidate, profile) == list(ARCHIVES)
    assert stored_period_rows(reserve, profile) == [
        *ARCHIVES,
        *NEW_PERIODS,
        *BATCH_STORED_ROWS,
    ]
    assert saved_parts(reserve, a_id, b_id) == expected.imported
    assert verified_sources(reserve, profile) == expected.sources
    return rollback


def _check_pending_rollback(page, files, confirmations, pending_excel, expected):
    from windows_smoke import assert_rejected, invoke

    profile, database, pending = files
    a_id, b_id = expected.source_ids
    marker_bytes = pending.read_bytes()
    assert_rejected(
        lambda: invoke(
            page,
            "smoke_personal_rename_source",
            {
                "revision": expected.updated[1],
                "sourceId": a_id,
                "name": "Заблокированное имя",
            },
        ),
        "Personal rename accepted a confirmed rollback",
        "подтверждённое переключение",
    )
    confirm_excel(
        page,
        confirmations,
        pending_excel,
        accept=True,
        expected_error="подтверждённое переключение личной базы",
    )
    assert (
        pending.read_bytes() == marker_bytes
        and snapshot(database, profile) == expected.updated
    )
    assert saved_parts(database, a_id, b_id) == expected.imported


def _check_restored_v4(page, files, settings_v4, a_id, navigate):
    from windows_smoke import assert_rejected, invoke

    profile, database, pending = files
    current = snapshot(database, profile)
    assert current[0] == 4 and current[2] == settings_v4 and not pending.exists()
    status = page.evaluate("window.__TAURI__.core.invoke('shared_workspace_status')")
    assert (
        not status.get("diagnostic_personal_excel")
        and not status["daily_source_filters"]
    )
    assert_rejected(
        lambda: invoke(
            page,
            "smoke_personal_rename_source",
            {
                "revision": current[1],
                "sourceId": a_id,
                "name": "Заблокированное имя",
            },
        ),
        "Personal rename accepted a restored v4 workspace",
        "недоступна вне подтверждённого временного профиля",
    )
    navigate(page, "storage")
    expect(page.locator("#reportPartsSettings")).to_be_hidden()
    navigate(page, "databases")
    return current


def _check_retained_v6(page, files, api, rollback, expected):
    from reference_personal_period_apply import BATCH_STORED_ROWS, NEW_PERIODS
    from reference_personal_period_preview import ARCHIVES

    profile, database, _ = files
    a_id, b_id = expected.source_ids
    retained = profile / rollback["retained_file"]
    archived = snapshot(retained, profile)
    assert archived == expected.updated
    assert verified_sources(retained, profile) == expected.sources
    assert saved_parts(retained, a_id, b_id) == expected.imported
    assert snapshot(expected.original_v4, profile) == expected.before
    assert (
        stored_period_rows(database, profile)
        == stored_period_rows(expected.original_v4, profile)
        == list(ARCHIVES)
    )
    assert stored_period_rows(retained, profile) == [
        *ARCHIVES,
        *NEW_PERIODS,
        *BATCH_STORED_ROWS,
    ]
    assert {
        path: sha256(path.read_bytes()).digest() for path in expected.preserved_files
    } == expected.preserved_files
    assert "v4 возвращена" in api(page, "nativeRestoreLaunchInfo")["message"]
    expect(page.locator("#databaseRestoreStatus")).to_contain_text("v4 возвращена")
    expect(page.locator("#preparePersonalSwitch")).to_contain_text("перейти на v6")
    return archived


def _switch_evidence(
    initial_import, imported, current, archived, periods, period_apply, a_id
):
    return {
        "unconfirmedProfileDenied": True,
        "nativeCancellationVerified": True,
        "pendingCancellationVerified": True,
        "v6Starts": 2,
        "updaterProbe": {
            "pendingDownloadRequests": 0,
            "cancelledDownloadRequests": 1,
            "fakeInstallerReached": True,
            "latePendingDownloadRequests": 1,
            "latePendingRejectedBeforeInstaller": True,
            "redirectDestinationRequests": 0,
        },
        "personalExcelFormVerified": True,
        "sourceIdsRetained": True,
        "diagnosticExcel": {
            "initialAmount": initial_import[1],
            "initialCount": initial_import[0],
            "count": imported[0],
            "amount": imported[1],
            "aAmount": imported[2],
            "bCount": imported[3][0],
            "bAmount": imported[3][1],
            "bWarningRetained": True,
            "confirmedPendingDenied": True,
        },
        "restoredSchema": current[0],
        "archivedSchema": archived[0],
        "archivedRevision": archived[1],
        "archivedSetting": archived[2]["orgNames"][1],
        "periodPreview": periods,
        "periodApply": period_apply,
        "rollbackCollision": {
            "occupiedDestinationRefused": True,
            "freeDestinationUsed": True,
            "earlierCopiesPreserved": True,
            "v4AndV6PeriodsPreserved": True,
        },
        "personalSourceRename": {
            "name": NAME,
            "id": a_id,
            "afterRestart": True,
            "partsUnchanged": True,
            "pendingDenied": True,
            "v4Denied": True,
        },
        "settingsPersonalSwitch": {
            "activation": True,
            "rollback": True,
            "ownedCancellation": True,
            "crossCancellationDeniedInBothDirections": True,
            "legacyPendingShownAndCancelled": True,
            "staleContextDenied": True,
        },
    }


def check_personal_v2_installed(
    workspace, installed_page, ready, navigate, api, confirmations_type
):
    from reference_personal_period_apply import (
        BATCH_PERIODS,
        NEW_PERIODS,
        check_personal_period_apply,
        check_reopened_personal_periods,
    )
    from reference_personal_period_preview import (
        check_personal_period_preview,
        seed_period_archives,
    )

    profile = workspace / "personal-v2"
    profile.mkdir()
    token = secrets.token_hex(32)
    (profile / MARKER).write_text(token, encoding="ascii")
    database = profile / "reports.sqlite3"
    pending = profile / ".analiz-restore-pending.json"
    files = _ProfileFiles(profile, database, pending)
    archive_count = 0

    def open_card(page, reports=0):
        ready(page, reports + archive_count)
        assert require_fixture_file(
            api(page, "info")["dataFile"], profile
        ) == database.resolve(strict=True)
        navigate(page, "databases")
        expect(page.locator("#importBackup")).to_be_visible()

    with installed_page(data_root=profile) as (page, _, _):
        open_card(page)
        orgs = _check_unconfirmed_profile(page, api, pending)
    settings_v4 = set_fixture_label(profile, orgs, 4, V4_LABEL)
    archive_count = seed_period_archives(
        require_fixture_file(database, profile), orgs[0]
    )

    with installed_page(data_root=profile, personal_v2_token=token) as (page, _, pid):
        open_card(page)
        confirmations = confirmations_type(pid, database)
        before, activation = _check_activation(
            page, files, api, confirmations, settings_v4
        )

    with installed_page(data_root=profile, personal_v2_token=token) as (page, _, pid):
        open_card(page)
        sources = _check_activated_database(
            page, files, api, settings_v4, activation, before
        )
        initial_import, imported = check_personal_excel(
            page, profile, database, confirmations_type(pid, database), sources, orgs
        )
        a_id, b_id = [source_id for _, source_id, _ in sources]
        source_ids = (a_id, b_id)
        previous_token = page.evaluate("window.sharedWorkspace.state.workspace_token")

    with installed_page(data_root=profile, personal_v2_token=token) as (page, _, pid):
        open_card(page, reports=1)
        reopened = _check_reopened_import(
            page, files, api, sources, source_ids, imported
        )
        confirmations = confirmations_type(pid, database)
        periods = check_personal_period_preview(
            page, profile, database, confirmations, previous_token
        )
        period_apply, cancelled_rollback = check_personal_period_apply(
            page, profile, database, confirmations, pending
        )
        previous_sources = sources
        sources = check_personal_source_rename(
            page, profile, database, confirmations, sources
        )
        assert verified_sources(database, profile) == sources

    original_v4, preserved_files = _preserved_rollback_files(
        profile, cancelled_rollback, activation, before, reopened, previous_sources
    )
    settings_v6 = set_fixture_label(profile, orgs, 6, V6_LABEL)
    with installed_page(data_root=profile, personal_v2_token=token) as (page, _, pid):
        open_card(page, reports=1 + len(NEW_PERIODS) + len(BATCH_PERIODS))
        updated = _check_reopened_settings(page, files, navigate, settings_v6, sources)
        confirmations = confirmations_type(pid, database)
        period_apply.update(
            check_reopened_personal_periods(
                page, database, confirmations, source_ids, imported
            )
        )
        navigate(page, "databases")
        expected = _RollbackExpectations(
            before=before,
            updated=updated,
            original_v4=original_v4,
            preserved_files=preserved_files,
            sources=sources,
            source_ids=source_ids,
            imported=imported,
        )
        pending_excel = _review_rollback_collision(
            page, files, confirmations, a_id, orgs, expected
        )
        rollback = _confirm_rollback(page, files, confirmations, expected)
        _check_pending_rollback(page, files, confirmations, pending_excel, expected)

    with installed_page(data_root=profile, personal_v2_token=token) as (page, _, _):
        open_card(page)
        current = _check_restored_v4(page, files, settings_v4, a_id, navigate)
        archived = _check_retained_v6(page, files, api, rollback, expected)
        evidence = _switch_evidence(
            initial_import, imported, current, archived, periods, period_apply, a_id
        )
    evidence["repeatedRollback"] = check_repeated_personal_rollback(
        workspace,
        installed_page,
        ready,
        navigate,
        confirmations_type,
        original_v4,
        orgs,
        archive_count,
    )
    return evidence
