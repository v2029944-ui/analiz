//! Native workbook review/apply for the verified local personal v6.
use super::*;
use crate::storage::{ensure_import_active, AppRestoreLock, ImportJob};

impl Runtime {
    pub fn personal_excel_sources(
        &self,
        lease: &AppRestoreLock,
        workspace: &str,
    ) -> Result<Vec<PartsSource>, String> {
        self.execute(Some(workspace), Access::PersonalOnly, |store| {
            lease.check_personal_excel(store)?;
            PartsSource::list(&store.connect()?).map_err(err)
        })
    }

    pub fn rename_personal_parts_source(
        &self,
        lease: &AppRestoreLock,
        workspace: &str,
        revision: i64,
        source_id: &str,
        name: &str,
        validate: impl FnOnce(&Storage) -> Result<(), String>,
    ) -> Result<PersonalSourceRenameReceipt, String> {
        self.execute(Some(workspace), Access::PersonalOnly, |store| {
            validate(store)?;
            lease.rename_personal_source(store, revision, source_id, name)
        })
    }

    /// Only the two short workspace checks and the actual SQLite operation
    /// pin Runtime state. No SQLite handle crosses the staging phase.
    pub fn review_personal_excel(
        &self,
        lease: &AppRestoreLock,
        input: WorkbookInput<'_>,
        replacement: PersonalLegacyReplacement<'_>,
        expected: Option<(&str, &PartsImportConfirmation)>,
        job: &ImportJob,
        validate_input: impl Fn(&Path) -> Result<(), String>,
    ) -> Result<PartsImportReview, String> {
        let WorkbookInput {
            workspace,
            source,
            options,
            source_id,
        } = input;
        if matches!(replacement, PersonalLegacyReplacement::Apply(_)) && expected.is_none()
            || matches!(replacement, PersonalLegacyReplacement::Preview) && expected.is_some()
        {
            return Err("Проверьте и явно подтвердите замену прежнего дня.".into());
        }
        let replace_legacy = !matches!(replacement, PersonalLegacyReplacement::None);
        let check = |store: &Storage| {
            validate_input(store.root())?;
            lease.check_personal_excel(store)?;
            let conn = store.connect()?;
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM report_data_sources WHERE id=?1)",
                    [source_id],
                    |row| row.get(0),
                )
                .map_err(err)?;
            if !exists {
                return Err("Выбранный источник F-32 отсутствует.".into());
            }
            Ok((
                store.root().canonicalize().map_err(err)?,
                read_model::revision(&conn)?,
            ))
        };
        let (profile, revision) = self.execute(Some(workspace), Access::PersonalOnly, check)?;
        validate_input(&profile)?;
        job.active_cancellation()?;
        let scratch = tempfile::tempdir_in(&profile).map_err(err)?;
        let area = StageArea::open(scratch.path().to_path_buf()).map_err(err)?;
        with_workbook(
            &area,
            source,
            options,
            job.cancellation_handle(),
            |prepared, options_key, cancel| {
                prepared.validate(cancel).map_err(err)?;
                self.execute(Some(workspace), Access::PersonalOnly, |store| {
                    if check(store)? != (profile.clone(), revision) {
                        return Err(
                            "Профиль или ревизия изменились. Повторите предпросмотр.".into()
                        );
                    }
                    ensure_import_active(cancel)?;
                    let inspect = |tx: &rusqlite::Transaction<'_>| {
                        if read_model::revision(tx)? != revision {
                            return Err("Ревизия изменилась. Повторите предпросмотр.".into());
                        }
                        let review = WorkbookReview {
                            workspace,
                            source,
                            selected_id: source_id,
                            options,
                            replace_legacy,
                        }
                        .inspect(
                            WorkbookTarget::Personal(&profile, tx),
                            prepared,
                            options_key,
                            expected,
                            cancel,
                            &mut "review",
                        )?;
                        validate_input(&profile)?;
                        lease.verify_personal_excel_file(store)?;
                        ensure_import_active(cancel)?;
                        prepared.validate_source_and_database(cancel).map_err(err)?;
                        Ok(review)
                    };
                    let backup = if let PersonalLegacyReplacement::Apply(
                        LegacyReplacementChoice::WithBackup { destination },
                    ) = replacement
                    {
                        // Validate the exact confirmation on the same prepared file.
                        // Roll back the trial write before taking the live backup.
                        let review =
                            lease.with_personal_excel_transaction(store, false, job, inspect)?;
                        let day = review
                            .legacy_replacement
                            .as_ref()
                            .ok_or("Замена прежнего отчёта не подтверждена.")?;
                        Some(personal_replacement_backup(
                            store,
                            revision,
                            day,
                            Path::new(destination),
                        )?)
                    } else {
                        None
                    };
                    lease.with_personal_excel_transaction(store, expected.is_some(), job, |tx| {
                        let review = inspect(tx)?;
                        if let Some((backup, verification)) = &backup {
                            if store.restore_preview(backup)?.verification != *verification {
                                return Err(
                                    "Проверенная копия изменилась. Замена остановлена.".into()
                                );
                            }
                        }
                        ensure_import_active(cancel)?;
                        Ok(review)
                    })
                })
            },
        )
    }
}

fn personal_replacement_backup(
    store: &Storage,
    revision: i64,
    day: &LegacyReplacementReview,
    destination: &Path,
) -> Result<(PathBuf, String), String> {
    if !destination.is_absolute() || destination.as_os_str().len() > 32767 {
        return Err("Выберите абсолютный путь к новой резервной копии.".into());
    }
    let parent = destination
        .parent()
        .ok_or("У копии нет папки.")?
        .canonicalize()
        .map_err(err)?;
    if parent.starts_with(store.root().canonicalize().map_err(err)?) {
        return Err("Сохраните копию отдельно от хранилища приложения.".into());
    }
    let backup = parent.join(destination.file_name().ok_or("Выберите имя файла копии.")?);
    let original = store.connect()?;
    let digest = report_digest(&original, day)?;
    if store.backup_sqlite_verified(&backup)? != revision {
        return Err("Ревизия резервной копии не соответствует предпросмотру.".into());
    }
    let copy = Connection::open_with_flags(&backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?;
    copy.execute_batch("BEGIN").map_err(err)?;
    let verified = recovery::check_snapshot_connection(&copy, true)?;
    if read_model::revision(&copy)? != revision || report_digest(&copy, day)? != digest {
        return Err("В копии нет точного прежнего отчёта. Замена остановлена.".into());
    }
    Ok((backup, verified.verification))
}

#[cfg(test)]
#[path = "tests/personal_parts_import_tests.rs"]
mod tests;
