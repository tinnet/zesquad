//! Splitting a long list into numbered pages.

/// One page of a list of `total` items, `per` a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// Which page, from 1.
    pub number: u32,
    /// How many pages there are; at least 1, so an empty list has an (empty) first page.
    pub count: u32,
    /// How many items come before this page's first.
    pub offset: u64,
    /// Items a page.
    pub per: u32,
}

impl Page {
    /// Page `asked` (from 1) of `total` items, `per` a page: the first when `asked` is missing
    /// or below 1, the last when past it. `per` is at least 1.
    #[must_use]
    pub fn new(total: u64, per: u32, asked: Option<u32>) -> Self {
        let per = per.max(1);
        let count = u32::try_from(total.div_ceil(u64::from(per)))
            .unwrap_or(u32::MAX)
            .max(1);
        let number = asked.unwrap_or(1).clamp(1, count);
        Self {
            number,
            count,
            offset: u64::from(number - 1) * u64::from(per),
            per,
        }
    }

    /// Whether everything fits on one page, so there's nothing to page through.
    #[must_use]
    pub fn single(&self) -> bool {
        self.count == 1
    }

    /// The page before, if any.
    #[must_use]
    pub fn previous(&self) -> Option<u32> {
        (self.number > 1).then(|| self.number - 1)
    }

    /// The page after, if any.
    #[must_use]
    pub fn next(&self) -> Option<u32> {
        (self.number < self.count).then(|| self.number + 1)
    }
}

/// The page numbers to offer for jumping, page `current` of `count`: the first and last, and
/// the pages either side of `current`, with `None` for a run left out ("…"). A run of one
/// page is shown rather than left out, as "…" would be no shorter.
#[must_use]
pub fn numbers(current: usize, count: usize) -> Vec<Option<usize>> {
    let current = current.clamp(1, count.max(1));
    let shown = |n: usize| n == 1 || n == count || n.abs_diff(current) <= 1;
    let mut out = Vec::new();
    let mut n = 1;
    while n <= count {
        if shown(n) {
            out.push(Some(n));
            n += 1;
        } else {
            let next = (n..=count).find(|&m| shown(m)).unwrap_or(count + 1);
            if next - n == 1 {
                out.push(Some(n));
            } else {
                out.push(None);
            }
            n = next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn pages_split_the_list() {
        let p = Page::new(45, 20, Some(2));
        assert_eq!(
            p,
            Page {
                number: 2,
                count: 3,
                offset: 20,
                per: 20
            }
        );
        assert_eq!((p.previous(), p.next()), (Some(1), Some(3)));
        assert!(!p.single());
        // Exactly full pages, and nothing.
        assert_eq!(Page::new(40, 20, None).count, 2);
        let empty = Page::new(0, 20, Some(3));
        assert_eq!((empty.number, empty.count, empty.offset), (1, 1, 0));
        assert!(empty.single());
        assert_eq!((empty.previous(), empty.next()), (None, None));
    }

    #[test]
    fn pages_asked_for_out_of_range_are_the_nearest() {
        assert_eq!(Page::new(45, 20, Some(0)).number, 1);
        assert_eq!(Page::new(45, 20, Some(9)).number, 3);
        assert_eq!(Page::new(45, 20, Some(9)).offset, 40);
        assert_eq!(Page::new(5, 0, None).per, 1);
    }

    #[test]
    fn page_numbers_skip_the_middle() {
        let n = |current, count| {
            numbers(current, count)
                .iter()
                .map(|n| n.map_or("…".to_owned(), |n| n.to_string()))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(n(1, 1), "1");
        assert_eq!(n(1, 0), "");
        assert_eq!(n(1, 2), "1 2");
        assert_eq!(n(1, 9), "1 2 … 9");
        assert_eq!(n(5, 9), "1 … 4 5 6 … 9");
        assert_eq!(n(9, 9), "1 … 8 9");
        // One page between isn't worth a "…".
        assert_eq!(n(4, 9), "1 2 3 4 5 … 9");
        assert_eq!(n(3, 5), "1 2 3 4 5");
    }

    proptest! {
        #[test]
        fn page_numbers_are_in_order_and_short(current in 0usize..40, count in 1usize..40) {
            let shown = numbers(current, count);
            let known: Vec<usize> = shown.iter().flatten().copied().collect();
            prop_assert!(known.windows(2).all(|w| w[0] < w[1]));
            prop_assert_eq!(known.first(), Some(&1));
            prop_assert_eq!(known.last(), Some(&count));
            prop_assert!(known.contains(&current.clamp(1, count)));
            prop_assert!(shown.len() <= 7);
            // A gap stands for at least two pages, and never two gaps in a row.
            for (i, n) in shown.iter().enumerate() {
                if n.is_none() {
                    let before = shown[i - 1].unwrap();
                    let after = shown[i + 1].unwrap();
                    prop_assert!(after - before > 2);
                }
            }
        }

        #[test]
        fn a_page_starts_inside_the_list(
            total in 0u64..10_000,
            per in 0u32..100,
            asked in proptest::option::of(0u32..1_000),
        ) {
            let p = Page::new(total, per, asked);
            prop_assert!(p.number >= 1 && p.number <= p.count);
            prop_assert!(total == 0 || p.offset < total);
            prop_assert!(u64::from(p.count) * u64::from(p.per) >= total);
            prop_assert!(u64::from(p.count - 1) * u64::from(p.per) < total.max(1));
            prop_assert_eq!(p.single(), p.previous().is_none() && p.next().is_none());
        }
    }
}
