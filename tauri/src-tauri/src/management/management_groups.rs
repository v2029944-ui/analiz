//! Bounded catalog pages and edits to groups and memberships.
use super::*;
use crate::storage::labels::unified_normalized;

#[derive(Clone, Copy)]
enum EmptyGroupPolicy {
    Prune,
    Reject,
}

#[derive(Debug, Serialize)]
pub struct CatalogVariant {
    pub handle: String,
    pub organization: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct UnifiedManagementRow {
    pub handle: Option<String>,
    pub id: Option<String>,
    pub name: String,
    pub organization: Option<String>,
    pub members: Option<i64>,
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<CatalogVariant>,
}
#[derive(Debug, Serialize)]
pub struct UnifiedManagementPage {
    pub rows: Vec<UnifiedManagementRow>,
    pub total: i64,
    pub grouped: i64,
    pub ungrouped: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hierarchy: bool,
}

impl Storage {
    /// Only the requested metadata page crosses IPC. Search and ordering stay in SQLite.
    pub fn unified_management_page(
        &self,
        revision: i64,
        kind: &str,
        query: &str,
        group: Option<i64>,
        offset: u32,
        limit: usize,
    ) -> Result<UnifiedManagementPage, String> {
        if !(1..=50).contains(&limit) {
            return Err("Размер страницы должен быть от 1 до 50.".into());
        }
        search(query)?;
        let mut c = self.management_read_connection()?;
        c.create_scalar_function(
            "unified_normalized",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC
                | rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            |ctx| Ok(unified_normalized(&ctx.get::<String>(0)?)),
        )
        .map_err(err)?;
        let locale: icu_provider::DataLocale = "ru".parse().map_err(err)?;
        let collator = icu_collator::Collator::try_new(&locale, Default::default()).map_err(err)?;
        c.create_collation("unified_ru", move |a, b| collator.compare(a, b))
            .map_err(err)?;
        let tx = settings_snapshot(&mut c, revision)?;
        let term = unified_normalized(query);
        let link_root = if kind == "group_tree" {
            unified_settings_io::group_parents_node(&tx)?
        } else {
            None
        };
        let table = match kind {
            "groups" => "SELECT CAST(handle AS TEXT) handle,id,name,NULL organization,members,NULL group_handle FROM management_groups".to_string(),
            "group_tree" => {
                let link_root = link_root.map_or_else(|| "NULL".to_owned(), |handle| handle.to_string());
                let condition = if let Some(parent) = group {
                    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM management_groups WHERE handle=?1)",
                        [parent], |row| row.get::<_, bool>(0)).map_err(err)?
                    {
                        return Err("Родительская группа не найдена.".into());
                    }
                    format!("WHERE l.parent_handle={parent}")
                } else if term.is_empty() {
                    "WHERE l.parent_handle IS NULL".into()
                } else {
                    String::new()
                };
                format!(
                    "WITH links AS (
                         SELECT a.handle child_handle,b.handle parent_handle
                         FROM management_nodes item
                         JOIN management_nodes child ON child.parent=item.handle AND child.field='child'
                         JOIN management_nodes parent ON parent.parent=item.handle AND parent.field='parent'
                         JOIN management_groups a ON a.id=child.value
                         JOIN management_groups b ON b.id=parent.value
                         WHERE item.parent={link_root}
                     )
                     SELECT CAST(g.handle AS TEXT) handle,g.id,g.name,NULL organization,g.members,
                            CAST(l.parent_handle AS TEXT) group_handle,
                            (SELECT COUNT(*) FROM links c WHERE c.parent_handle=g.handle) children
                     FROM management_groups g LEFT JOIN links l ON l.child_handle=g.handle {condition}"
                )
            }
            "members" => {
                let handle = group.filter(|h| *h > 0).ok_or("Выберите группу.")?;
                if !tx.query_row("SELECT EXISTS(SELECT 1 FROM management_groups WHERE handle=?1)", [handle], |r| r.get::<_, bool>(0)).map_err(err)? { return Err("Группа не найдена.".into()); }
                format!("SELECT CAST(handle AS TEXT) handle,NULL id,work name,NULL organization,NULL members,CAST(group_handle AS TEXT) group_handle FROM management_members WHERE group_handle={handle}")
            },
            "catalog_services" => "SELECT CAST(MIN(handle) AS TEXT) handle,NULL id,work name,NULL organization,COUNT(*) members,NULL group_handle FROM management_catalog GROUP BY work".into(),
            "catalog_variants" => {
                let representative = group.filter(|handle| *handle > 0).ok_or("Выберите услугу.")?;
                format!("SELECT CAST(handle AS TEXT) handle,NULL id,work name,organization,NULL members,NULL group_handle FROM management_catalog WHERE work=(SELECT work FROM management_catalog WHERE handle={representative})")
            },
            "catalog" => "SELECT CAST(handle AS TEXT) handle,NULL id,work name,organization,NULL members,NULL group_handle FROM management_catalog".to_string(),
            "works" => {
                ensure_rows(&tx)?;
                "SELECT NULL handle,NULL id,work name,NULL organization,NULL members,(SELECT CAST(MIN(group_handle) AS TEXT) FROM management_members m WHERE m.work=w.work) group_handle FROM (SELECT work FROM report_rows UNION SELECT work FROM management_catalog UNION SELECT work FROM management_members) w".to_string()
            },
            _ => return Err("Неизвестная страница настроек.".into()),
        };
        let children = if kind == "group_tree" {
            "children"
        } else {
            "NULL"
        };
        let (filter, prefix_order) = if term.is_empty() {
            ("", "")
        } else {
            (
                "WHERE instr(unified_normalized(name),?1)>0",
                "CASE WHEN substr(unified_normalized(name),1,length(?1))=?1 THEN 0 ELSE 1 END,",
            )
        };
        let grouped_count = if kind == "works" {
            "COUNT(group_handle)"
        } else {
            "0"
        };
        let counts_sql = format!("SELECT COUNT(*),{grouped_count} FROM ({table}) {filter}");
        let search_param = (!term.is_empty()).then_some(&term);
        let (total, grouped): (i64, i64) = tx
            .query_row(
                &counts_sql,
                rusqlite::params_from_iter(search_param),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(err)?;
        let mut stmt = tx.prepare(&format!("SELECT handle,id,name,organization,members,group_handle,{children} FROM ({table}) {filter} ORDER BY {prefix_order}name COLLATE unified_ru,name,handle LIMIT ?2 OFFSET ?3")).map_err(err)?;
        let mut rows = stmt
            .query_map(params![term, limit as i64, offset], |r| {
                Ok(UnifiedManagementRow {
                    handle: r.get(0)?,
                    id: r.get(1)?,
                    name: r.get(2)?,
                    organization: r.get(3)?,
                    members: r.get(4)?,
                    group: r.get(5)?,
                    children: r.get(6)?,
                    variants: Vec::new(),
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        // The preview is bounded even when many records share one exact work name.
        if kind == "catalog_services" {
            let mut variants = tx.prepare("SELECT CAST(handle AS TEXT),organization FROM management_catalog WHERE work=?1 ORDER BY CAST(handle AS TEXT) LIMIT 4").map_err(err)?;
            for row in &mut rows {
                row.variants = variants
                    .query_map([&row.name], |r| {
                        Ok(CatalogVariant {
                            handle: r.get(0)?,
                            organization: r.get(1)?,
                        })
                    })
                    .map_err(err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
            }
        }
        Ok(UnifiedManagementPage {
            rows,
            total,
            grouped,
            ungrouped: total - grouped,
            hierarchy: link_root.is_some(),
        })
    }

    pub fn unified_group_member_names(
        &self,
        revision: i64,
        group: i64,
    ) -> Result<Vec<String>, String> {
        let mut connection = self.management_connect()?;
        let tx = settings_snapshot(&mut connection, revision)?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM management_groups WHERE handle=?1)",
                [group],
                |row| row.get(0),
            )
            .map_err(err)?;
        if !exists {
            return Err("Группа не найдена.".into());
        }
        let mut statement = tx.prepare(
            "SELECT work FROM management_members WHERE group_handle=?1 ORDER BY handle LIMIT ?2",
        ).map_err(err)?;
        let works = statement
            .query_map(params![group, MAX_GROUP_WORKS + 1], |row| row.get(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        if works.len() > MAX_GROUP_WORKS {
            return Err(format!("В группе допускается до {MAX_GROUP_WORKS} работ."));
        }
        Ok(works)
    }

    pub fn unified_save_group(
        &self,
        revision: i64,
        handle: Option<i64>,
        id: &str,
        name: &str,
        works: &[String],
    ) -> Result<ManagementReceipt, String> {
        self.save_group(revision, handle, id, name, works, EmptyGroupPolicy::Prune)
    }

    pub(in crate::storage) fn stage_group_preserving_groups(
        &self,
        revision: i64,
        handle: Option<i64>,
        id: &str,
        name: &str,
        works: &[String],
    ) -> Result<SettingsEditor, String> {
        self.stage_group(revision, handle, id, name, works, EmptyGroupPolicy::Reject)
    }

    fn save_group(
        &self,
        revision: i64,
        handle: Option<i64>,
        id: &str,
        name: &str,
        works: &[String],
        empty_groups: EmptyGroupPolicy,
    ) -> Result<ManagementReceipt, String> {
        self.management_commit_settings(self.stage_group(
            revision,
            handle,
            id,
            name,
            works,
            empty_groups,
        )?)
    }

    fn stage_group(
        &self,
        revision: i64,
        handle: Option<i64>,
        id: &str,
        name: &str,
        works: &[String],
        empty_groups: EmptyGroupPolicy,
    ) -> Result<SettingsEditor, String> {
        if name.trim().is_empty()
            || name.len() > 1024
            || id.len() > 128
            || works.len() > MAX_GROUP_WORKS
        {
            return Err(format!(
                "Введите название и выберите не более {MAX_GROUP_WORKS} работ."
            ));
        }
        for work in works {
            if work.trim().is_empty() || work.len() > 4096 {
                return Err("Некорректное название работы.".into());
            }
        }
        let mut editor = self.management_begin_settings(
            revision,
            256 * 1024 * 1024,
            Arc::new(ManagementJob::new()),
        )?;
        editor.unified_save_group(handle, id, name, works, empty_groups)?;
        Ok(editor)
    }

    pub fn unified_delete_groups(
        &self,
        revision: i64,
        handles: Option<&[i64]>,
        confirmed_count: usize,
        backup: Option<&Path>,
        confirmed: bool,
    ) -> Result<ManagementReceipt, String> {
        self.delete_groups_using(
            revision,
            handles,
            confirmed_count,
            backup,
            confirmed,
            |editor, _| self.management_commit_settings(editor),
        )
    }

    pub(in crate::storage) fn delete_groups_using(
        &self,
        revision: i64,
        handles: Option<&[i64]>,
        confirmed_count: usize,
        backup: Option<&Path>,
        confirmed: bool,
        commit: impl FnOnce(
            SettingsEditor,
            Option<(&Path, String)>,
        ) -> Result<ManagementReceipt, String>,
    ) -> Result<ManagementReceipt, String> {
        if !confirmed || confirmed_count == 0 {
            return Err("Подтвердите удаление групп.".into());
        }
        if let Some(handles) = handles {
            if handles.len() != confirmed_count
                || handles.len() > 10_000
                || handles
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    != handles.len()
            {
                return Err("Некорректный список удаляемых групп.".into());
            }
        }
        let mut editor = self.management_begin_settings(
            revision,
            256 * 1024 * 1024,
            Arc::new(ManagementJob::new()),
        )?;
        let job = editor.job.clone();
        let clear = editor.mutate(|c| {
            let parent = settings(c)?.1;
            let total: usize = c.query_row(
                "SELECT COUNT(*) FROM management_nodes WHERE parent=?1 AND kind='object'",
                [parent], |row| row.get(0),
            ).map_err(err)?;
            let clear = confirmed_count == total;
            if confirmed_count > total || (handles.is_none() && !clear) {
                return Err("Список групп изменился. Повторите действие.".into());
            }
            unified_settings_io::update_links_before_bulk_deletion(c, parent, handles, clear, &job)?;
            if let Some(handles) = handles {
                for &handle in handles {
                    belongs(c, handle, parent, "object")?;
                    remove_node(c, handle)?;
                }
            } else {
                c.execute(
                    "WITH RECURSIVE descendants(handle) AS (
                        SELECT handle FROM management_nodes WHERE parent=?1 AND kind='object'
                        UNION ALL SELECT n.handle FROM management_nodes n JOIN descendants d ON n.parent=d.handle
                     ) DELETE FROM management_nodes WHERE handle IN descendants",
                    [parent],
                ).map_err(err)?;
            }
            Ok(clear)
        })?;
        let verified = if let Some(backup) = backup.filter(|_| clear) {
            if self.backup_sqlite_verified(backup)? != revision {
                return Err("База изменилась при создании копии. Повторите действие.".into());
            }
            Some((backup, self.restore_preview(backup)?.verification))
        } else {
            None
        };
        commit(editor, verified)
    }

    pub fn unified_assign_work(
        &self,
        revision: i64,
        work: &str,
        group: Option<i64>,
    ) -> Result<ManagementReceipt, String> {
        self.unified_assign_works(revision, &[work.to_owned()], group)
    }

    pub fn unified_assign_works(
        &self,
        revision: i64,
        works: &[String],
        group: Option<i64>,
    ) -> Result<ManagementReceipt, String> {
        self.management_commit_settings(self.stage_assignment(
            revision,
            works,
            group,
            EmptyGroupPolicy::Prune,
        )?)
    }

    pub(in crate::storage) fn stage_assignment_preserving_groups(
        &self,
        revision: i64,
        works: &[String],
        group: Option<i64>,
    ) -> Result<SettingsEditor, String> {
        self.stage_assignment(revision, works, group, EmptyGroupPolicy::Reject)
    }

    fn stage_assignment(
        &self,
        revision: i64,
        works: &[String],
        group: Option<i64>,
        empty_groups: EmptyGroupPolicy,
    ) -> Result<SettingsEditor, String> {
        if group.is_some() {
            if !(1..=MAX_GROUP_WORKS).contains(&works.len()) {
                return Err(format!(
                    "Для назначения группы выберите от 1 до {MAX_GROUP_WORKS} работ."
                ));
            }
        } else {
            batch(works.len())?;
        }
        if works
            .iter()
            .any(|work| work.trim().is_empty() || work.len() > 4096)
        {
            return Err("Некорректное название работы.".into());
        }
        let mut editor = self.management_begin_settings(
            revision,
            256 * 1024 * 1024,
            Arc::new(ManagementJob::new()),
        )?;
        match group {
            Some(target) => editor.assign_works_to_group(works, target, empty_groups)?,
            None => editor.unassign_works(works, empty_groups)?,
        }
        Ok(editor)
    }
}

impl SettingsEditor {
    fn assign_works_to_group(
        &mut self,
        works: &[String],
        group: i64,
        empty_groups: EmptyGroupPolicy,
    ) -> Result<(), String> {
        self.mutate(|c| {
            let groups = settings(c)?.1;
            let target = works_node(c, group)?;
            c.execute_batch("CREATE TEMP TABLE unified_selected_works(work TEXT PRIMARY KEY, position INTEGER NOT NULL) WITHOUT ROWID;
                CREATE TEMP TABLE unified_touched_groups(handle INTEGER PRIMARY KEY);").map_err(err)?;
            let count = {
                let mut insert = c.prepare(
                    "INSERT INTO unified_selected_works VALUES(?1, ?2) ON CONFLICT(work) DO NOTHING",
                ).map_err(err)?;
                let mut count = 0;
                for (position, work) in works.iter().enumerate() {
                    count += insert.execute(params![work, position]).map_err(err)?;
                }
                count
            };
            let kept: usize = c.query_row("SELECT COUNT(*) FROM management_nodes
                WHERE parent=?1 AND value NOT IN (SELECT work FROM unified_selected_works)", [target], |row| row.get(0)).map_err(err)?;
            if kept + count > MAX_GROUP_WORKS {
                return Err(format!("В группе допускается до {MAX_GROUP_WORKS} работ. Уточните отбор."));
            }
            c.execute("INSERT OR IGNORE INTO unified_touched_groups
                SELECT g.handle FROM management_nodes g
                JOIN management_nodes w ON w.parent=g.handle AND w.field='works' AND w.kind='array'
                JOIN management_nodes n ON n.parent=w.handle AND n.kind='string'
                JOIN unified_selected_works s ON s.work=n.value WHERE g.parent=?1", [groups]).map_err(err)?;
            c.execute("DELETE FROM management_nodes WHERE kind='string'
                AND value IN (SELECT work FROM unified_selected_works)
                AND parent IN (SELECT w.handle FROM management_nodes w
                    JOIN unified_touched_groups g ON w.parent=g.handle WHERE w.field='works' AND w.kind='array')",
                []).map_err(err)?;
            c.execute("INSERT INTO management_nodes(parent,ordinal,field,kind,value)
                SELECT ?1,(SELECT COALESCE(MAX(ordinal),-1) FROM management_nodes WHERE parent=?1)
                    + row_number() OVER (ORDER BY position),NULL,'string',work FROM unified_selected_works",
                [target]).map_err(err)?;
            unified_remove_empty_groups(c, Some(group), empty_groups)
        })
    }
}

fn unified_remove_work(c: &Connection, work: &str) -> Result<(), String> {
    // Record only source groups actually losing this work. Pre-existing empty
    // groups may carry user metadata and are unrelated to this edit.
    c.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS unified_touched_groups(handle INTEGER PRIMARY KEY);",
    )
    .map_err(err)?;
    c.execute("INSERT OR IGNORE INTO unified_touched_groups SELECT g.handle FROM management_nodes g JOIN management_nodes w ON w.parent=g.handle AND w.field='works' AND w.kind='array' JOIN management_nodes n ON n.parent=w.handle AND n.kind='string' AND n.value=?1 WHERE g.parent=?2",params![work,settings(c)?.1]).map_err(err)?;
    c.execute("DELETE FROM management_nodes WHERE kind='string' AND value=?1 AND parent IN (SELECT w.handle FROM management_nodes w JOIN management_nodes g ON w.parent=g.handle WHERE w.field='works' AND w.kind='array' AND g.parent=?2)", params![work,settings(c)?.1]).map_err(err)?;
    Ok(())
}
pub(super) fn check_tree_group_id(c: &Connection, groups: i64, id: &str) -> Result<(), String> {
    if unified_settings_io::group_parents_node(c)?.is_some()
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM management_nodes g JOIN management_nodes n
             ON n.parent=g.handle AND n.field='id' WHERE g.parent=?1 AND n.value=?2)",
            params![groups, id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(err)?
    {
        return Err("Идентификатор группы уже существует.".into());
    }
    Ok(())
}

fn unified_remove_empty_groups(
    c: &Connection,
    except: Option<i64>,
    policy: EmptyGroupPolicy,
) -> Result<(), String> {
    if unified_settings_io::group_parents_node(c)?.is_some() {
        return Ok(());
    }
    loop {
        let id:Option<i64>=c.query_row("SELECT g.handle FROM management_nodes g JOIN unified_touched_groups touched ON touched.handle=g.handle JOIN management_nodes w ON w.parent=g.handle AND w.field='works' WHERE g.parent=?1 AND (?2 IS NULL OR g.handle<>?2) AND NOT EXISTS(SELECT 1 FROM management_nodes n WHERE n.parent=w.handle) LIMIT 1",params![settings(c)?.1,except],|r|r.get(0)).optional().map_err(err)?;
        match (id, policy) {
            (None, _) => return Ok(()),
            (Some(id), EmptyGroupPolicy::Prune) => remove_node(c, id)?,
            (Some(_), EmptyGroupPolicy::Reject) => return Err(
                "Перенос последней работы приведёт к удалению другой группы. Сначала исключите работу из её состава отдельным сохранением.".into(),
            ),
        }
    }
}
impl SettingsEditor {
    fn unassign_works(
        &mut self,
        works: &[String],
        empty_groups: EmptyGroupPolicy,
    ) -> Result<(), String> {
        self.mutate(|c| {
            let mut seen = std::collections::HashSet::new();
            for work in works {
                if seen.insert(work) {
                    unified_remove_work(c, work)?;
                }
            }
            unified_remove_empty_groups(c, None, empty_groups)
        })
    }

    fn unified_save_group(
        &mut self,
        handle: Option<i64>,
        id: &str,
        name: &str,
        works: &[String],
        empty_groups: EmptyGroupPolicy,
    ) -> Result<(), String> {
        self.mutate(|c| {
            let parent = settings(c)?.1;
            check_group_name(c, parent, handle, name)?;
            let target = if let Some(h) = handle {
                belongs(c, h, parent, "object")?;
                scalar(c, h, "name", ManagementScalar::String(name.into()))?;
                h
            } else {
                if id.trim().is_empty() {
                    return Err("Недопустимый идентификатор группы.".into());
                }
                check_tree_group_id(c, parent, id)?;
                let h = add(c, parent, None, "object", None)?;
                scalar(c, h, "id", ManagementScalar::String(id.into()))?;
                scalar(c, h, "name", ManagementScalar::String(name.into()))?;
                add(c, h, Some("works"), "array", None)?;
                h
            };
            let target_works = works_node(c, target)?;
            c.execute(
                "DELETE FROM management_nodes WHERE parent=?1",
                [target_works],
            )
            .map_err(err)?;
            let mut seen = std::collections::HashSet::new();
            for work in works {
                if seen.insert(work) {
                    unified_remove_work(c, work)?;
                    add(c, target_works, None, "string", Some(work))?;
                }
            }
            if !works.is_empty() {
                unified_remove_empty_groups(c, Some(target), empty_groups)?;
            }
            Ok(())
        })
    }
}
