//! Compact page ranges shared by catalog and search navigation.

/// An actionable page number or an omitted range in the navigation bar.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PageItem {
    Number(i64),
    /// At least two omitted pages immediately before this page number.
    Gap(i64),
}

/// Keep both ends and the current neighborhood visible in long ranges.
pub(crate) fn page_items(page: i64, last: i64) -> Vec<PageItem> {
    if last <= 7 {
        return (1..=last).map(PageItem::Number).collect();
    }

    let page = page.clamp(1, last);
    let start = (page - 1).clamp(2, last - 2);
    let end = page.saturating_add(1).clamp(3, last - 1);
    let mut items = vec![PageItem::Number(1)];
    let mut previous = 1;
    for number in (start..=end).chain(std::iter::once(last)) {
        match number - previous {
            2 => items.push(PageItem::Number(previous + 1)),
            3.. => items.push(PageItem::Gap(number)),
            _ => {}
        }
        items.push(PageItem::Number(number));
        previous = number;
    }
    items
}

#[cfg(test)]
mod tests {
    use super::{PageItem::*, page_items};

    #[test]
    fn lists_all_pages_in_short_ranges() {
        assert_eq!(page_items(3, 7), (1..=7).map(Number).collect::<Vec<_>>());
    }

    #[test]
    fn shows_neighbors_and_two_gaps_in_the_middle() {
        assert_eq!(
            page_items(6, 12),
            [
                Number(1),
                Gap(5),
                Number(5),
                Number(6),
                Number(7),
                Gap(12),
                Number(12)
            ]
        );
    }

    #[test]
    fn shows_the_only_omitted_page_near_an_edge() {
        assert_eq!(
            page_items(4, 12),
            [
                Number(1),
                Number(2),
                Number(3),
                Number(4),
                Number(5),
                Gap(12),
                Number(12)
            ]
        );
    }

    #[test]
    fn keeps_navigation_near_the_end_if_results_shrink() {
        assert_eq!(
            page_items(20, 12),
            [Number(1), Gap(10), Number(10), Number(11), Number(12)]
        );
    }
}
