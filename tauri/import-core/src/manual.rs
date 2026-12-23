//! Bounded sheet discovery for manual imports. A sample is never a conversion.
use super::*;

const LAYOUT_ROWS: u32 = 64;

#[derive(Default)]
struct Sheet {
    last: (u32, u32),
    adjacent_to_text: bool,
    // At most the three fields of a simple first-row header. An ambiguous
    // header is resolved later from the validated sheet by the real detector.
    header: Vec<u32>,
    omitted: bool,
}

#[derive(Default)]
pub(super) struct Projection {
    sheets: std::collections::BTreeMap<String, Sheet>,
    requested: Option<(String, Vec<bool>)>,
    unordered: bool,
    // Shared strings may follow the sheets in the archive. Resolve only live
    // references but validate every index, including those in skipped cells.
    strings: Vec<u64>,
    highest: Option<u64>,
}

impl Projection {
    fn selected(sheet: &str, fields: &[TripleMapping], limits: Limits) -> Result<Self> {
        if fields.is_empty() || fields.len() > 684 || sheet.len() > 2048 {
            return Err(fail("invalid projection"));
        }
        let mut keep = vec![false; limits.columns as usize + 1];
        for mapping in fields {
            for col in [mapping.work_col, mapping.count_col, mapping.amount_col] {
                if col == 0 || col > limits.columns {
                    return Err(fail("cell coordinate limit"));
                }
                keep[col as usize] = true;
            }
        }
        Ok(Self { requested: Some((sheet.to_owned(), keep)), ..Self::default() })
    }

    pub(super) fn keep(&mut self, name: &str, c: &Pending) -> bool {
        if !self.sheets.contains_key(name) {
            self.sheets.insert(name.to_owned(), Sheet::default());
        }
        let sheet = self.sheets.get_mut(name).unwrap();
        let coord = (c.row, c.col);
        let first = sheet.last == (0, 0);
        // The normal reader checks uniqueness via the complete primary key.
        // Do not rely on a filtered key if ordering is not strictly increasing.
        if sheet.last >= coord {
            self.unordered = true;
        }
        // Header recognition tests words and exact column adjacency. Plain
        // integers cannot match those words. Retain numeric dates immediately
        // to the right of text (including unresolved shared strings).
        let header = c.row <= LAYOUT_ROWS && (c.row == 1 || c.formula
            || (sheet.adjacent_to_text && sheet.last == (c.row, c.col - 1))
            || !matches!(c.kind.as_str(), "" | "n")
            || !c.value.bytes().all(|b| b.is_ascii_digit()));
        sheet.adjacent_to_text = matches!(c.kind.as_str(), "s" | "inlineStr" | "str");
        sheet.last = coord;
        let keep = if let Some((target, cols)) = &self.requested {
            first || (name == target && (header || cols[c.col as usize]))
        } else {
            if c.row == 1 && sheet.header.len() < 4 {
                sheet.header.push(c.col);
            }
            first || header || (sheet.header.len() == 3 && sheet.header.contains(&c.col))
        };
        sheet.omitted |= !keep;
        keep
    }

    pub(super) fn reference(&mut self, index: i64, keep: bool, limits: Limits) -> Result<()> {
        // Even an empty <si/> occupies five bytes of the bounded component.
        let id = u64::try_from(index).map_err(|_| fail("missing shared string reference"))?;
        if id >= limits.component_bytes.min(128 << 20) / 5 {
            return Err(fail("missing shared string reference"));
        }
        self.highest = Some(self.highest.map_or(id, |prev| prev.max(id)));
        if keep {
            let word = (id / 64) as usize;
            if self.strings.len() <= word {
                self.strings.resize(word + 1, 0);
            }
            self.strings[word] |= 1u64 << (id % 64);
        }
        Ok(())
    }

    pub(super) fn referenced(&self, index: u64) -> bool {
        self.strings.get((index / 64) as usize)
            .is_some_and(|bits| bits & (1u64 << (index % 64)) != 0)
    }

    pub(super) fn finish(&mut self, count: u64) -> Result<()> {
        if self.highest.is_some_and(|id| id >= count) {
            return Err(fail("missing shared string reference"));
        }
        self.strings = Vec::new();
        Ok(())
    }

    fn covers(&self, name: &str, fields: &[TripleMapping]) -> bool {
        let Some(sheet) = self.sheets.get(name) else { return false };
        if let Some((target, cols)) = &self.requested {
            return name == target && fields.iter().all(|m| {
                [m.work_col, m.count_col, m.amount_col].iter()
                    .all(|col| cols.get(*col as usize) == Some(&true))
            });
        }
        !sheet.omitted || (sheet.header.len() == 3 && fields.iter().all(|m| {
            [m.work_col, m.count_col, m.amount_col].iter().all(|col| sheet.header.contains(col))
        }))
    }
}

impl StageArea {
    /// Retain only the layout window, a presence marker for sheets starting
    /// below it and the three columns of an unambiguous single triple.
    pub fn discover_manual(&self, path: &Path, limits: Limits, cancel: &AtomicBool,
        progress: impl FnMut(&Stats)) -> Result<Stage<'_>> {
        self.project(path, limits, cancel, Projection::default(), progress)
    }

    fn project(&self, path: &Path, limits: Limits, cancel: &AtomicBool, plan: Projection,
        mut progress: impl FnMut(&Stats)) -> Result<Stage<'_>> {
        check_cancel(cancel)?;
        let canonical = fs::canonicalize(path)?;
        let file = File::open(&canonical)?;
        let stage = self.ingest_file(canonical, file, None, limits, cancel, &mut progress, Some(plan))?;
        if fingerprint(path, cancel, limits.archive_bytes)? != stage.bound_hash {
            return Err(fail("source changed during ingestion"));
        }
        if stage.projection.as_ref().is_some_and(|p| p.unordered) {
            let before = stage.bound_hash.clone();
            drop(stage);
            let full = self.ingest(path, limits, cancel, progress)?;
            if full.bound_hash != before {
                return Err(fail("source changed during ingestion"));
            }
            return Ok(full);
        }
        Ok(stage)
    }
}

impl Stage<'_> {
    pub(super) fn require_fields(&self, sheet: &str, mappings: &[TripleMapping]) -> Result<()> {
        if self.projection.as_ref().is_some_and(|p| !p.covers(sheet, mappings)) {
            return Err(fail("incomplete worksheet projection"));
        }
        Ok(())
    }
}

impl Stage<'static> {
    /// Resolve the actual converter dependencies before conversion. If a
    /// selection changes, stream the same bytes with the new column set.
    /// The calendar converter depends on all pairs, merges and other sheets.
    pub fn select_manual(self, options: Option<&LegacyOptions>, cancel: &AtomicBool) -> Result<Self> {
        check_cancel(cancel)?;
        let Some(projection) = &self.projection else { return Ok(self) };
        if projection.sheets.values().all(|sheet| !sheet.omitted) {
            let mut complete = self;
            complete.projection = None;
            return Ok(complete);
        }
        let next = if let Some(cfg) = options {
            let detected;
            let fields = match &cfg.mappings {
                Some(values) => values,
                None => {
                    detected = report_stage::detect(&self.db, &cfg.sheet)?;
                    &detected
                }
            };
            if fields.is_empty() || projection.covers(&cfg.sheet, fields) {
                return Ok(self);
            }
            Some(Projection::selected(&cfg.sheet, fields, self.limits)?)
        } else {
            None
        };
        let area = StageArea {
            root: self.dir.path().parent().ok_or_else(|| fail("invalid staging root"))?.to_owned(),
            recovery_lock: std::sync::Arc::clone(&self._recovery_lock),
        };
        let hash = self.bound_hash.clone();
        let source = self.source_path.clone();
        let limits = self.limits;
        drop(self);
        let fresh = match next {
            Some(plan) => area.project(&source, limits, cancel, plan, |_| {})?,
            None => area.ingest(&source, limits, cancel, |_| {})?,
        };
        if fresh.bound_hash != hash {
            return Err(fail("source changed during selection"));
        }
        Ok(fresh.retain())
    }
}
