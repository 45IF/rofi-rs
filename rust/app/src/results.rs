pub const PAGE_ROWS: usize = 6;

pub struct Results {
    rows: Vec<usize>,
    selected: usize,
    first: usize,
    page_rows: usize,
}

impl Default for Results {
    fn default() -> Self {
        Self::with_page_rows(PAGE_ROWS)
    }
}

impl Results {
    pub fn with_page_rows(page_rows: usize) -> Self {
        assert!(page_rows > 0);
        Self {
            rows: Vec::new(),
            selected: 0,
            first: 0,
            page_rows,
        }
    }

    pub fn set_page_rows(&mut self, page_rows: usize) {
        assert!(page_rows > 0);
        self.page_rows = page_rows;
        self.keep_visible();
    }

    pub fn page_rows(&self) -> usize {
        self.page_rows
    }

    pub fn replace(&mut self, rows: Vec<usize>) {
        *self = Self {
            rows,
            ..Self::with_page_rows(self.page_rows)
        };
    }

    pub fn refresh(&mut self, rows: Vec<usize>, keep: Option<usize>) {
        let selection = keep.and_then(|keep| rows.iter().position(|&row| row == keep));
        if let Some(position) = selection {
            self.rows = rows;
            self.selected = position;
            self.keep_visible();
        } else {
            self.replace(rows);
        }
    }

    pub fn select_row(&mut self, row: usize) {
        if let Some(position) = self.rows.iter().position(|&candidate| candidate == row) {
            self.selected = position;
            self.keep_visible();
        }
    }

    pub fn navigated(&self) -> Option<usize> {
        if self.selected == 0 {
            None
        } else {
            self.selected()
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.rows.get(self.selected).copied()
    }

    pub fn visible(&self, slot: usize) -> Option<(usize, bool)> {
        if slot >= self.page_rows {
            return None;
        }
        let position = self.first + slot;
        self.rows
            .get(position)
            .map(|&row| (row, position == self.selected))
    }

    pub fn move_by(&mut self, amount: isize, wrap: bool) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        self.selected = match (self.selected, amount) {
            (0, -1) if wrap => last,
            (selected, 1) if wrap && selected == last => 0,
            (selected, amount) => selected.saturating_add_signed(amount).min(last),
        };
        self.keep_visible();
    }

    fn keep_visible(&mut self) {
        self.first = self.first.clamp(
            self.selected.saturating_sub(self.page_rows - 1),
            self.selected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_keeps_navigated_result_when_possible() {
        let mut results = Results::default();
        results.replace(vec![10, 20, 30]);
        assert_eq!(results.navigated(), None);
        results.move_by(2, false);
        assert_eq!(results.navigated(), Some(30));
        results.refresh(vec![1, 2, 3, 4, 5, 6, 7], Some(7));
        assert_eq!(results.visible(5), Some((7, true)));
        results.refresh(vec![4, 5, 6], Some(7));
        assert_eq!(results.selected(), Some(4));
    }

    #[test]
    fn selection_stays_visible_and_wrap_reveals_the_other_end() {
        let mut results = Results::default();
        results.replace((100..116).collect());
        assert_eq!(results.visible(0), Some((100, true)));
        results.move_by(-1, true);
        assert_eq!(results.visible(5), Some((115, true)));
        results.move_by(1, true);
        assert_eq!(results.visible(0), Some((100, true)));
        results.move_by(PAGE_ROWS as isize, false);
        assert_eq!(results.visible(5), Some((106, true)));
        results.replace(vec![42]);
        assert_eq!(results.selected(), Some(42));
        assert_eq!(results.visible(1), None);
        results.replace(vec![]);
        results.move_by(1, true);
        assert_eq!(results.selected(), None);
    }
}
