use super::*;

/// Only settings edits whose storage implementations leave report documents and
/// source tables alone. F-32 applies membership changes without pruning groups.
pub enum ReportIndependentEdit {
    CreateEmptyGroup {
        id: String,
        name: String,
    },
    CreateGroupWithMembers {
        id: String,
        name: String,
        works: Vec<String>,
    },
    AssignWorks {
        works: Vec<String>,
        group: Option<i64>,
    },
    CreateGroupUnder {
        id: String,
        name: String,
        parent: Option<i64>,
    },
    MoveGroup {
        group: i64,
        parent: Option<i64>,
    },
    RenameGroup {
        handle: i64,
        name: String,
    },
    SaveGroupMembers {
        handle: i64,
        id: String,
        name: String,
        works: Vec<String>,
    },
    AddCatalogEntry {
        work: String,
        organization: Option<String>,
    },
    UpdateCatalogEntry {
        handle: i64,
        work: String,
        organization: Option<String>,
    },
}

impl ReportIndependentEdit {
    // Use the same staging editor in personal v6 and shared F-32 candidates.
    // Membership edits must never implicitly delete another group.
    pub(in crate::storage) fn stage_settings(
        self,
        store: &Storage,
        revision: i64,
    ) -> Result<SettingsEditor, String> {
        use ReportIndependentEdit::*;
        let edit = match self {
            CreateEmptyGroup { id, name } => {
                return store.stage_group_preserving_groups(revision, None, &id, &name, &[])
            }
            CreateGroupWithMembers { id, name, works } => {
                return store.stage_group_preserving_groups(revision, None, &id, &name, &works)
            }
            SaveGroupMembers {
                handle,
                id,
                name,
                works,
            } => {
                return store.stage_group_preserving_groups(
                    revision,
                    Some(handle),
                    &id,
                    &name,
                    &works,
                )
            }
            AssignWorks { works, group } => {
                return store.stage_assignment_preserving_groups(revision, &works, group)
            }
            CreateGroupUnder { id, name, parent } => {
                return store
                    .stage_group_tree(revision, GroupTreeEdit::Create { id, name, parent })
                    .map(|(editor, _)| editor)
            }
            MoveGroup { group, parent } => {
                return store
                    .stage_group_tree(revision, GroupTreeEdit::Move { group, parent })
                    .map(|(editor, _)| editor)
            }
            RenameGroup { handle, name } => {
                if name.trim().is_empty() || name.len() > 1024 {
                    return Err("Group name must contain 1..1024 UTF-8 bytes".into());
                }
                SettingsEdit::RenameGroup { handle, name }
            }
            AddCatalogEntry { work, organization } => {
                if work.trim().is_empty() {
                    return Err("Введите название.".into());
                }
                SettingsEdit::CreateCatalog { work, organization }
            }
            UpdateCatalogEntry {
                handle,
                work,
                organization,
            } => SettingsEdit::UpdateCatalog {
                handle,
                work,
                organization,
            },
        };
        let mut editor = store.management_begin_settings(
            revision,
            256 * 1024 * 1024,
            Arc::new(ManagementJob::new()),
        )?;
        editor.apply(edit)?;
        Ok(editor)
    }
}
