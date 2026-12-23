//! Worksheet geometry and header dates for wide reports.
use super::*;

impl WideReader<'_> {
    fn value(&self, sheet: &str, row: u32, col: u32) -> Result<Option<(String, String, bool)>> {
        Ok(self.db.query_row(&format!("SELECT {},c.kind,EXISTS(SELECT 1 FROM date_styles d WHERE d.style=CAST(coalesce(nullif(c.style,''),'0') AS INTEGER)) FROM cells c LEFT JOIN strings s ON c.kind='s' AND s.id=CAST(c.value AS INTEGER) WHERE c.sheet=?1 AND c.row_num=?2 AND c.col_num=?3",resolved()),params![sheet,row,col],|r|Ok((r.get::<_,Option<String>>(0)?.unwrap_or_default(),r.get(1)?,r.get(2)?))).optional()?)
    }
    pub(super) fn header_value(
        &self,
        sheet: &str,
        row: u32,
        col: u32,
        local: bool,
    ) -> Result<Option<(String, String, bool)>> {
        let merge:Option<(u32,u32,u32)>=self.db.query_row("SELECT r,c,end_col FROM merges WHERE sheet=?1 AND r<=?2 AND end_row>=?2 AND c<=?3 AND end_col>=?3 ORDER BY seq LIMIT 1",params![sheet,row,col],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        if local && merge.is_some_and(|(_, c, e)| e - c > 1) {
            return Ok(None);
        }
        if let Some(v) = self.value(sheet, row, col)? {
            if !blank(&v.0) {
                return Ok(Some(v));
            }
        }
        if let Some((r, c, _)) = merge {
            self.value(sheet, r, c)
        } else {
            Ok(None)
        }
    }
    pub(super) fn header_rows(&self) -> Result<rusqlite::Statement<'_>> {
        Ok(self.db.prepare("SELECT row_num FROM cells WHERE sheet=?1 AND col_num=?3 AND row_num<=?2 UNION SELECT min(end_row,?2) FROM merges WHERE sheet=?1 AND c<=?3 AND end_col>=?3 AND r<=?2 ORDER BY 1 DESC")?)
    }
    pub(super) fn info(
        &self,
        sheet: &str,
        manual: Option<&WideMapping>,
        min_pairs: usize,
        orgs: &[String; 4],
        cancel: &AtomicBool,
    ) -> Result<Option<Info>> {
        let p = &self.patterns;
        let (height, width): (u32, u32) = self.db.query_row(
            "SELECT coalesce(max(row_num),0),coalesce(max(col_num),0) FROM cells WHERE sheet=?1",
            [sheet],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // Paired daily columns have a separate, bounded layout. The wider
        // address space for explicit triples must never index its lookup table.
        if width > 2048 {
            return Err(fail("Для листа шире 2048 столбцов выберите тройки столбцов вручную."));
        }
        if let Some(m) = manual {
            if m.header_row == 0
                || m.header_row > height
                || [m.work_col, m.first_day_col]
                    .iter()
                    .any(|c| *c == 0 || *c > 2048)
                || m.total_count_col.is_some_and(|c| c == 0 || c > 2048)
                || m.total_amount_col.is_some_and(|c| c == 0 || c > 2048)
            {
                return Err(fail("Проверьте номера строк и столбцов."));
            }
            if m.total_amount_col.is_some() && m.total_count_col.is_none() {
                return Err(fail(
                    "Укажите столбец итогового количества вместе с итоговой суммой.",
                ));
            }
            let end = m.total_count_col.unwrap_or(width + 1);
            let pairs = (m.first_day_col..end.saturating_sub(1))
                .step_by(2)
                .map(|q| Pair { q, a: q + 1 })
                .collect::<Vec<_>>();
            let totals = m.total_count_col.map(|q| Pair {
                q,
                a: m.total_amount_col.unwrap_or(q + 1),
            });
            if end <= m.first_day_col
                || (end - m.first_day_col) % 2 != 0
                || pairs.is_empty()
                || pairs.len() > 1024
                || pairs.iter().any(|x| x.q == m.work_col || x.a == m.work_col)
                || totals.is_some_and(|x| {
                    x.a > 2048
                        || x.a == x.q
                        || x.q == m.work_col
                        || x.a == m.work_col
                        || pairs.iter().any(|y| y.q == x.a || y.a == x.a)
                })
            {
                return Err(fail("Проверьте пары столбцов количества и суммы."));
            }
            return Ok(Some(Info {
                work: m.work_col,
                header: m.header_row,
                pairs,
                totals,
            }));
        }
        let mut st=self.db.prepare(&format!("SELECT c.row_num,c.col_num,{} FROM cells c LEFT JOIN strings s ON c.kind='s' AND s.id=CAST(c.value AS INTEGER) WHERE c.sheet=?1 ORDER BY c.row_num,c.col_num",resolved()))?;
        let mut rs = st.query([sheet])?;
        let (mut current, mut quantity) = (0, None);
        let mut pairs = Vec::new();
        while let Some(r) = rs.next()? {
            check_cancel(cancel)?;
            let row: u32 = r.get(0)?;
            let col: u32 = r.get(1)?;
            let val = normalize(&r.get::<_, Option<String>>(2)?.unwrap_or_default());
            if row != current {
                if pairs.len() >= min_pairs {
                    if let Some(i) =
                        self.detect_work(sheet, current, std::mem::take(&mut pairs), orgs, cancel)?
                    {
                        return Ok(Some(i));
                    }
                }
                pairs.clear();
                quantity = None;
                current = row;
            }
            if quantity == Some(col - 1) && p.amount.is_match(&val) {
                pairs.push(Pair { q: col - 1, a: col });
                quantity = None;
            } else {
                quantity = p.quantity.is_match(&val).then_some(col);
            }
        }
        if pairs.len() >= min_pairs {
            return self.detect_work(sheet, current, pairs, orgs, cancel);
        }
        Ok(None)
    }
    fn detect_work(
        &self,
        sheet: &str,
        header: u32,
        pairs: Vec<Pair>,
        orgs: &[String; 4],
        cancel: &AtomicBool,
    ) -> Result<Option<Info>> {
        let p = &self.patterns;
        let mut candidates: BTreeSet<u32> = (1..pairs[0].q).collect();
        for pair in &pairs {
            if pair.q > 1 {
                candidates.insert(pair.q - 1);
            }
        }
        let mut work = None;
        for &col in &candidates {
            check_cancel(cancel)?;
            let label = self
                .header_value(sheet, header, col, false)?
                .map(|v| normalize(&v.0))
                .unwrap_or_default();
            if p.work.is_match(&label) && !p.quantity.is_match(&label) && !p.amount.is_match(&label)
            {
                if work.is_some() {
                    return Ok(None);
                }
                work = Some(col);
            }
        }
        let mut org_column = None;
        // Scan each candidate using the column index, without retaining any rows.
        for &col in &candidates {
            let mut st=self.db.prepare(&format!("SELECT {} FROM cells c INDEXED BY cells_by_column LEFT JOIN strings s ON c.kind='s' AND s.id=CAST(c.value AS INTEGER) WHERE c.sheet=?1 AND c.col_num=?2 AND c.row_num>?3",resolved()))?;
            let mut rows = st.query(params![sheet, col, header])?;
            while let Some(r) = rows.next()? {
                check_cancel(cancel)?;
                let v: String = r.get::<_, Option<String>>(0)?.unwrap_or_default();
                if orgs.iter().any(|o| normalize(o) == normalize(&v)) {
                    if org_column.is_some_and(|c| c != col) {
                        return Ok(None);
                    }
                    org_column = Some(col);
                    break;
                }
            }
        }
        let Some(work) = work.or(org_column.filter(|c| *c < pairs[0].q)) else {
            return Ok(None);
        };
        if work >= pairs[0].q {
            return Ok(None);
        }
        Ok(Some(Info {
            work,
            header,
            pairs,
            totals: None,
        }))
    }
    /// Classify only repeated structures with explicit work and metric headers.
    /// One triple is compatible with both layouts.
    fn worksheet_layout(&self, sheet: &str) -> Result<Option<&'static str>> {
        let p = &self.patterns;
        let mut stmt = self.db.prepare(&format!("SELECT c.row_num,c.col_num,{} FROM cells c LEFT JOIN strings s ON c.kind='s' AND s.id=CAST(c.value AS INTEGER) WHERE c.sheet=?1 AND c.row_num<=64 ORDER BY c.row_num,c.col_num", resolved()))?;
        let mut rows = stmt.query([sheet])?;
        let mut work = BTreeMap::<u32, BTreeSet<u32>>::new();
        let mut pairs = BTreeMap::<u32, Vec<u32>>::new();
        let mut totals = BTreeMap::<u32, u32>::new();
        let mut quantity = None;
        while let Some(row) = rows.next()? {
            let r: u32 = row.get(0)?;
            let c: u32 = row.get(1)?;
            let value = normalize(&row.get::<_, Option<String>>(2)?.unwrap_or_default());
            if p.work.is_match(&value) && !p.amount.is_match(&value) && !p.quantity.is_match(&value)
            {
                work.entry(r).or_default().insert(c);
            }
            if p.total.is_match(&value) {
                totals.entry(c).or_insert(r);
            }
            if quantity == Some((r, c - 1)) && p.amount.is_match(&value) {
                pairs.entry(r).or_default().push(c - 1);
            }
            quantity = p.quantity.is_match(&value).then_some((r, c));
        }
        let mut hint = None;
        for (row, mut cols) in pairs {
            cols.retain(|q| {
                ![*q, *q + 1]
                    .iter()
                    .any(|col| totals.get(col).is_some_and(|r| *r <= row))
            });
            if cols.len() < 2 {
                continue;
            }
            let Some((_, labels)) = work.range(..=row).next_back() else {
                continue;
            };
            let next = if cols.iter().all(|c| labels.contains(&(c - 1))) {
                Some("legacy")
            } else if labels.len() == 1
                && labels.first().is_some_and(|c| *c < cols[0])
                && cols.windows(2).all(|pair| pair[1] == pair[0] + 2)
            {
                Some("daily-wide")
            } else {
                None
            };
            if next.is_none() || hint.is_some_and(|prior| Some(prior) != next) {
                return Ok(None);
            }
            hint = next;
        }
        Ok(hint)
    }
}

impl Stage<'_> {
    pub fn worksheet_layout(&self, sheet: &str) -> Result<Option<&'static str>> {
        WideReader::new(&self.db).worksheet_layout(sheet)
    }

    /// Old auto rules apply their kind and start to ordinary blocks. A shared
    /// calendar with adjacent daily headers retained its own dates and sheets.
    pub fn classic_daily_workbook(
        &self,
        book: &[(String, String)],
        orgs: &[String; 4],
        cancel: &AtomicBool,
    ) -> Result<bool> {
        if book.is_empty() || book.len() > 12 {
            return Ok(false);
        }
        let reader = WideReader::new(&self.db);
        let mut active = Vec::new();
        for (_, sheet) in book {
            check_cancel(cancel)?;
            if self.page(sheet, 0, 1)?.is_empty() {
                continue;
            }
            if reader.worksheet_layout(sheet)? != Some("daily-wide") {
                return Ok(false);
            }
            active.push(sheet);
        }
        if active.is_empty() {
            return Ok(false);
        }
        self.wide_setup(cancel)?;
        let date1904 = uses_1904_epoch(&self.db)?;
        for sheet in active {
            let Some(info) = reader.info(sheet, None, 2, orgs, cancel)? else {
                return Ok(false);
            };
            let mut previous: Option<NaiveDate> = None;
            let mut adjacent = false;
            // Two adjacent calendar starts rule out non-overlapping weeks or months.
            // Full conversion still verifies every pair, date and control total.
            for pair in info.pairs.iter().take(3) {
                let Some((parts, _, _)) =
                    reader.pair_date(sheet, &info, *pair, "detect-day", date1904, cancel)?
                else {
                    break;
                };
                let Some(date) =
                    NaiveDate::from_ymd_opt(parts.year.unwrap_or(2000), parts.month, parts.day)
                else {
                    return Ok(false);
                };
                if previous.is_some_and(|d| d.succ_opt() == Some(date)) {
                    adjacent = true;
                    break;
                }
                previous = Some(date);
            }
            if !adjacent {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn detect_wide(
        &mut self,
        cfg: &WideOptions,
        cancel: Arc<AtomicBool>,
    ) -> Result<Vec<WideSheet>> {
        validate(cfg)?;
        check_cancel(&cancel)?;
        let interrupted = cancel.clone();
        self.db
            .progress_handler(10000, Some(move || interrupted.load(Ordering::Acquire)))?;
        let result = (|| {
            let reader = WideReader::new(&self.db);
            self.wide_setup(&cancel)?;
            let mut found = Vec::new();
            for (name, path) in self.sheet_names()? {
                if !cfg.sheets.is_empty() && !cfg.sheets.contains(&name) {
                    continue;
                }
                check_cancel(&cancel)?;
                if let Some(i) = reader.info(
                    &path,
                    cfg.mappings.get(&name),
                    2,
                    &cfg.organizations,
                    &cancel,
                )? {
                    if found.len() >= 12 {
                        return Err(fail("more than 12 daily sheets; select an explicit subset"));
                    }
                    found.push(WideSheet {
                        name,
                        component: path,
                        header_row: i.header,
                        work_col: i.work,
                        pairs: i.pairs.len(),
                    });
                }
            }
            if cfg
                .sequential_periods
                .keys()
                .any(|name| !found.iter().any(|s| &s.name == name))
            {
                return Err(fail("sequential period refers to an unused worksheet"));
            }
            Ok(found)
        })();
        let reset = self.db.progress_handler(0, None::<fn() -> bool>);
        let found = result?;
        reset?;
        Ok(found)
    }
}

impl WideReader<'_> {
    fn column_date(
        &self,
        sheet: &str,
        info: &Info,
        col: u32,
        period_kind: &str,
        date1904: bool,
        cancel: &AtomicBool,
    ) -> Result<Option<ColumnDate>> {
        let p = &self.patterns;
        let mut month = None;
        let mut st = self.header_rows()?;
        let mut rows = st.query(params![sheet, info.header, col])?;
        while let Some(r) = rows.next()? {
            check_cancel(cancel)?;
            let row: u32 = r.get(0)?;
            if let Some((v, kind, styled)) = self.header_value(sheet, row, col, true)? {
                if let Some(parts) =
                    period_header_date(&v, &kind, styled, date1904, period_kind, p)?
                {
                    return Ok(Some(ColumnDate {
                        parts,
                        row,
                        col,
                        month_only: false,
                    }));
                }
                if month.is_none() && period_kind != "detect-day" {
                    if let Some(parts) = month_header_date(&v, &kind, p)? {
                        month = Some(ColumnDate {
                            parts,
                            row,
                            col,
                            month_only: true,
                        });
                    }
                }
            }
        }
        let mut st = self.header_rows()?;
        let mut rows = st.query(params![sheet, info.header.saturating_sub(1), col])?;
        while let Some(r) = rows.next()? {
            check_cancel(cancel)?;
            let row: u32 = r.get(0)?;
            let day = self
                .header_value(sheet, row, col, true)?
                .map(|v| v.0)
                .unwrap_or_default();
            if day.len() > 2 || day.is_empty() || !day.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let mut higher = self.header_rows()?;
            let mut hr = higher.query(params![sheet, row.saturating_sub(1), col])?;
            while let Some(h) = hr.next()? {
                check_cancel(cancel)?;
                let n: u32 = h.get(0)?;
                if let Some((label, kind, _)) = self.header_value(sheet, n, col, false)? {
                    if let Some(mut parts) = month_header_date(&label, &kind, p)? {
                        parts.day = day.parse()?;
                        return Ok(Some(ColumnDate {
                            parts,
                            row,
                            col,
                            month_only: false,
                        }));
                    }
                }
            }
        }
        Ok(month)
    }
    pub(super) fn pair_date(
        &self,
        sheet: &str,
        i: &Info,
        pair: Pair,
        period_kind: &str,
        date1904: bool,
        cancel: &AtomicBool,
    ) -> Result<Option<(Parts, u32, u32)>> {
        let a = self.column_date(sheet, i, pair.q, period_kind, date1904, cancel)?;
        let b = self.column_date(sheet, i, pair.a, period_kind, date1904, cancel)?;
        // A merged month can cover both metrics while only one names the day.
        let (mut selected, other) = match (a, b) {
            (Some(a), Some(b)) if a.month_only && !b.month_only => (b, Some(a)),
            (Some(a), b) => (a, b),
            (None, Some(b)) => (b, None),
            (None, None) => return Ok(None),
        };
        if let Some(other) = other {
            let a = &mut selected.parts;
            let b = other.parts;
            if (!other.month_only && a.day != b.day)
                || a.month != b.month
                || matches!((a.year,b.year),(Some(x),Some(y))if x!=y)
                || matches!((a.year,b.suffix),(Some(x),Some(y))if x%100!=y)
                || matches!((b.year,a.suffix),(Some(x),Some(y))if x%100!=y)
                || matches!((a.suffix,b.suffix),(Some(x),Some(y))if x!=y)
            {
                return Err(fail("quantity and amount header dates conflict"));
            }
            a.year = a.year.or(b.year);
            a.suffix = a.suffix.or(b.suffix);
        }
        if selected.month_only && period_kind != "month" {
            return Err(fail("В заголовке указан месяц. Проверьте период отчёта."));
        }
        Ok(Some((selected.parts, selected.row, selected.col)))
    }
}
