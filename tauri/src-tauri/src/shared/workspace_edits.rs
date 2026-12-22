//! Edits and reviewed transfers through the active workspace.
use super::*;
use crate::storage::{management, AppRestoreLock, UnifiedReportDeletion};

impl Runtime {
    pub fn edit_report_independent_settings(
        &self,
        workspace_token: Option<&str>,
        revision: i64,
        edit: ReportIndependentEdit,
    ) -> Result<ManagementReceipt, String> {
        self.execute_inner(workspace_token, Access::Write, true, |store| {
            if store.parts_checkout {
                return store.management_commit_settings(edit.stage_settings(store, revision)?);
            }
            use ReportIndependentEdit::*;
            match edit {
                CreateEmptyGroup { id, name } => {
                    store.unified_save_group(revision, None, &id, &name, &[])
                }
                CreateGroupUnder { id, name, parent } => store
                    .unified_group_tree_edit(revision, GroupTreeEdit::Create { id, name, parent }),
                MoveGroup { group, parent } => {
                    store.unified_group_tree_edit(revision, GroupTreeEdit::Move { group, parent })
                }
                SaveGroupMembers {
                    handle,
                    id,
                    name,
                    works,
                } => store.unified_save_group(revision, Some(handle), &id, &name, &works),
                CreateGroupWithMembers { id, name, works } => {
                    store.unified_save_group(revision, None, &id, &name, &works)
                }
                AssignWorks { works, group } => store.unified_assign_works(revision, &works, group),
                RenameGroup { .. } | AddCatalogEntry { .. } | UpdateCatalogEntry { .. } => {
                    store.management_commit_settings(edit.stage_settings(store, revision)?)
                }
            }
        })
    }

    pub fn edit_personal_ab_settings(
        &self,
        lease: &AppRestoreLock,
        workspace: &str,
        revision: i64,
        edit: ReportIndependentEdit,
        validate: impl FnOnce(&Storage) -> Result<(), String>,
    ) -> Result<ManagementReceipt, String> {
        self.execute(Some(workspace), Access::PersonalOnly, |store| {
            lease.edit_personal_settings(store, revision, edit, validate)
        })
    }

    pub fn rename_organizations(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        expected: i64,
        names: &[String],
        destination: &Path,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.rename_personal_ab_organizations(store, expected, names, destination, job)
            });
        }
        self.execute_prepared(workspace, Access::Write, PartsWrite::RenameOrganizations, |store| {
            Ok((store.unified_rename_organizations(expected, names, destination, job)?, None))
        })
    }

    pub fn add_catalog_from_workbook(
        &self,
        workspace_token: Option<&str>,
        revision: i64,
        source: &Path,
        hash: &str,
        confirmed: bool,
    ) -> Result<UnifiedCatalogReceipt, String> {
        self.execute_inner(workspace_token, Access::Write, true, |store| {
            store.unified_catalog_apply(revision, source, hash, confirmed)
        })
    }

    pub fn preview_metric_import(
        &self,
        workspace_token: Option<&str>,
        input: MetricImport<'_>,
    ) -> Result<MetricReview, String> {
        self.execute(workspace_token, Access::Read, |store| {
            store.preview_metric_import(
                input,
                workspace_token.filter(|_| store.parts_checkout || store.personal_parts_read_only),
            )
        })
    }

    pub fn apply_metric_import(
        &self,
        workspace_token: Option<&str>,
        input: MetricImport<'_>,
        review_token: &str,
    ) -> Result<MetricReceipt, String> {
        self.execute_inner(workspace_token, Access::Write, true, |store| {
            store.apply_metric_import(
                input,
                review_token,
                workspace_token.filter(|_| store.parts_checkout),
            )
        })
    }

    pub fn apply_workspace_metric_import(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        input: MetricImport<'_>,
        review_token: &str,
    ) -> Result<MetricReceipt, String> {
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.apply_personal_metric_import(store, input, review_token, workspace)
            });
        }
        self.apply_metric_import(workspace, input, review_token)
    }

    #[cfg(test)]
    pub(crate) fn delete_workspace_report(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        id: String,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        self.delete_workspace_report_reviewed(lease, workspace, revision, None, id, job)
    }

    pub fn delete_workspace_report_reviewed(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        generation: Option<u64>,
        id: String,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        let scope = UnifiedReportDeletion::Selected {
            ids: vec![id.clone()],
        };
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.delete_personal_reports(store, revision, &scope, 1, job)
            });
        }
        self.execute_reviewed_change(workspace, generation, |store| {
            let receipt = if store.parts_checkout {
                store.unified_delete_reports(revision, &scope, 1, job)?
            } else {
                store.management_delete_report(revision, &id, job)?
            };
            Ok((receipt, None))
        })
    }

    #[cfg(test)]
    pub(crate) fn delete_workspace_reports(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        scope: &UnifiedReportDeletion,
        confirmed_count: i64,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        self.delete_workspace_reports_reviewed(
            lease,
            ReviewedWorkspace {
                workspace,
                revision,
                generation: None,
            },
            scope,
            confirmed_count,
            job,
        )
    }

    pub fn delete_workspace_reports_reviewed(
        &self,
        lease: &AppRestoreLock,
        target: ReviewedWorkspace<'_>,
        scope: &UnifiedReportDeletion,
        confirmed_count: i64,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        let ReviewedWorkspace {
            workspace,
            revision,
            generation,
        } = target;
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.delete_personal_reports(store, revision, scope, confirmed_count, job)
            });
        }
        self.execute_reviewed_change(workspace, generation, |store| {
            store
                .unified_delete_reports(revision, scope, confirmed_count, job)
                .map(|receipt| (receipt, None))
        })
    }

    pub(crate) fn delete_personal_workspace_flat_group(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        handle: i64,
    ) -> Result<ManagementReceipt, String> {
        self.execute(workspace, Access::PersonalOnly, |store| {
            lease.delete_personal_flat_group(store, revision, handle)
        })
    }

    pub fn delete_workspace_flat_group(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        generation: Option<u64>,
        handle: i64,
    ) -> Result<ManagementReceipt, String> {
        if self.status()?.personal_excel {
            return self.delete_personal_workspace_flat_group(lease, workspace, revision, handle);
        }
        self.execute_reviewed_change(workspace, generation, |store| {
            let mut editor = store.management_begin_settings(
                revision,
                256 * 1024 * 1024,
                Arc::new(ManagementJob::new()),
            )?;
            editor.delete_group(handle)?;
            store
                .management_commit_settings(editor)
                .map(|receipt| (receipt, None))
        })
    }

    #[cfg(test)]
    pub(crate) fn delete_workspace_group_tree(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        edit: GroupTreeEdit,
        backup: Option<&Path>,
    ) -> Result<ManagementReceipt, String> {
        self.delete_workspace_group_tree_reviewed(lease, workspace, revision, None, edit, backup)
    }

    pub fn delete_workspace_group_tree_reviewed(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        generation: Option<u64>,
        edit: GroupTreeEdit,
        backup: Option<&Path>,
    ) -> Result<ManagementReceipt, String> {
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.delete_personal_group_tree(store, revision, edit, backup)
            });
        }
        self.execute_reviewed_change(workspace, generation, |store| {
            let mut reserve = None;
            let receipt =
                store.edit_group_tree_using(revision, edit, backup, |editor, backup| {
                    if store.parts_checkout {
                        reserve = backup.map(|(path, verification)| ReplacementBackup {
                            path: path.to_owned(),
                            verification,
                        });
                    }
                    store.management_commit_settings(editor)
                })?;
            Ok((receipt, reserve))
        })
    }

    pub fn delete_workspace_groups_reviewed(
        &self,
        lease: &AppRestoreLock,
        target: ReviewedWorkspace<'_>,
        handles: Option<&[i64]>,
        count: usize,
        backup: Option<&Path>,
        confirmed: bool,
    ) -> Result<ManagementReceipt, String> {
        let ReviewedWorkspace {
            workspace,
            revision,
            generation,
        } = target;
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.delete_personal_groups(store, revision, handles, count, backup, confirmed)
            });
        }
        self.execute_reviewed_change(workspace, generation, |store| {
            let mut reserve = None;
            let receipt = store.delete_groups_using(
                revision,
                handles,
                count,
                backup,
                confirmed,
                |editor, backup| {
                    if store.parts_checkout {
                        reserve = backup.map(|(path, verification)| ReplacementBackup {
                            path: path.to_owned(),
                            verification,
                        });
                    }
                    store.management_commit_settings(editor)
                },
            )?;
            Ok((receipt, reserve))
        })
    }

    pub fn import_workspace_groups_reviewed(
        &self,
        lease: &AppRestoreLock,
        target: ReviewedWorkspace<'_>,
        source: &Path,
        hash: &str,
        confirmed: bool,
        recovery: Option<&Path>,
    ) -> Result<(ManagementReceipt, Option<PathBuf>), String> {
        let ReviewedWorkspace {
            workspace,
            revision,
            generation,
        } = target;
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.import_personal_groups(store, revision, source, hash, confirmed, recovery)
            });
        }
        let (mut receipt, path, shared_parts) =
            self.execute_reviewed_change(workspace, generation, |store| {
                let (receipt, backup) = store.import_groups_using(
                    revision,
                    source,
                    hash,
                    confirmed,
                    recovery,
                    |editor| store.management_commit_settings(editor),
                )?;
                let path = backup.as_ref().map(|(path, _)| path.clone());
                let reserve = if store.parts_checkout {
                    backup.map(|(path, verification)| ReplacementBackup { path, verification })
                } else {
                    None
                };
                Ok(((receipt, path, store.parts_checkout), reserve))
            })?;
        if let Some(directory) = path
            .as_deref()
            .and_then(Path::parent)
            .filter(|_| shared_parts)
        {
            management::complete_group_recovery(directory, &mut receipt);
        }
        Ok((receipt, path))
    }

    #[cfg(test)]
    pub(crate) fn clear_workspace_reports(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        self.clear_workspace_reports_reviewed(lease, workspace, revision, None, job)
    }

    pub fn clear_workspace_reports_reviewed(
        &self,
        lease: &AppRestoreLock,
        workspace: Option<&str>,
        revision: i64,
        generation: Option<u64>,
        job: &ManagementJob,
    ) -> Result<ManagementReceipt, String> {
        if self.status()?.personal_excel {
            return self.execute(workspace, Access::PersonalOnly, |store| {
                lease.clear_personal_reports(store, revision, job)
            });
        }
        self.execute_reviewed_change(workspace, generation, |store| {
            store
                .unified_clear_reports(revision, job)
                .map(|receipt| (receipt, None))
        })
    }

    fn check_transfer_workspace(
        &self,
        state: &mut State,
        workspace_token: Option<&str>,
    ) -> Result<(), String> {
        Self::checked_workspace(state, workspace_token)?;
        if state.selection.folder.is_none() {
            return Err("Подключите общую базу для переноса отчётов.".into());
        }
        self.latest(state)?;
        if !state.available || state.checkout.is_none() {
            return Err("Общая база недоступна.".into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn preview_report_transfer(
        &self,
        workspace_token: Option<&str>,
        page: usize,
        direction: TransferDirection,
        period: Option<&TransferPeriod>,
    ) -> Result<TransferPreview, String> {
        self.review_report_transfer(workspace_token, page, direction, period, None)
    }

    pub fn review_report_transfer(
        &self,
        workspace_token: Option<&str>,
        page: usize,
        direction: TransferDirection,
        period: Option<&TransferPeriod>,
        selection: Option<&TransferSelection>,
    ) -> Result<TransferPreview, String> {
        let mut state = self.state.write().map_err(err)?;
        self.check_transfer_workspace(&mut state, workspace_token)?;
        let shared = &state
            .checkout
            .as_ref()
            .ok_or("Общая база недоступна.")?
            .storage;
        let personal = &state.personal;
        match direction {
            TransferDirection::ToShared => {
                shared.report_transfer_preview(personal, page, direction, period, selection)
            }
            TransferDirection::ToPersonal => {
                personal.report_transfer_preview(shared, page, direction, period, selection)
            }
        }
    }

    #[cfg(test)]
    pub fn preview_personal_transfer(
        &self,
        workspace_token: Option<&str>,
        page: usize,
    ) -> Result<TransferPreview, String> {
        self.preview_report_transfer(workspace_token, page, TransferDirection::ToShared, None)
    }

    #[cfg(test)]
    pub fn apply_personal_transfer(
        &self,
        workspace_token: Option<&str>,
        source_revision: i64,
        target_revision: i64,
        selected_ids: Vec<String>,
    ) -> Result<TransferReceipt, String> {
        self.apply_report_transfer(
            workspace_token,
            source_revision,
            target_revision,
            selected_ids,
            TransferDirection::ToShared,
        )
    }

    #[cfg(test)]
    pub fn apply_report_transfer(
        &self,
        workspace_token: Option<&str>,
        source_revision: i64,
        target_revision: i64,
        selected_ids: Vec<String>,
        direction: TransferDirection,
    ) -> Result<TransferReceipt, String> {
        self.apply_reviewed_report_transfer(
            None,
            workspace_token,
            &TransferSelection {
                source_revision,
                target_revision,
                selected_ids,
            },
            direction,
        )
    }

    pub fn apply_reviewed_report_transfer(
        &self,
        lease: Option<&AppRestoreLock>,
        workspace_token: Option<&str>,
        selection: &TransferSelection,
        direction: TransferDirection,
    ) -> Result<TransferReceipt, String> {
        let _action = WorkspaceAction::enter(&self.state)?;
        let mut state = self.state.write().map_err(err)?;
        self.check_transfer_workspace(&mut state, workspace_token)?;
        let checkout = state.checkout.as_ref().ok_or("Общая база недоступна.")?;
        let backup_dir = self.root.join("transfer-backups");
        let personal = &state.personal;
        let copy = |shared: &Storage| {
            if personal.personal_parts_read_only {
                return lease
                    .ok_or("Не удалось подтвердить блокировку личной базы для переноса.")?
                    .transfer_ordinary_reports(
                        personal,
                        shared,
                        selection,
                        &backup_dir,
                        direction,
                    );
            }
            let (source, target) = match direction {
                TransferDirection::ToShared => (personal, shared),
                TransferDirection::ToPersonal => (shared, personal),
            };
            target.import_selected_reports(source, selection, &backup_dir, direction, || {
                target.connect()
            })
        };
        if direction == TransferDirection::ToPersonal {
            return copy(&checkout.storage);
        }
        let mut candidate = self.fork_for_change(&state, checkout)?;
        candidate.storage.inherit_folder_import(&checkout.storage);
        let receipt = copy(&candidate.storage)?;
        state.selection.config = Some(candidate.storage.local_config()?);
        self.save_selection(&state.selection)?;
        self.publish_candidate_with_reserve(&mut state, candidate, None, ChangeReview {
            replace: true, ..Default::default()
        })?;
        Ok(receipt)
    }
}
