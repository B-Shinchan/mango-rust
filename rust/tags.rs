pub(crate) const TAG_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TagSet(u16);

impl TagSet {
    pub(crate) const FIRST: Self = Self(1);

    pub(crate) fn single(index: usize) -> Self {
        assert!(index < TAG_COUNT);
        Self(1 << index)
    }

    pub(crate) fn first(self) -> usize {
        self.0.trailing_zeros() as usize
    }

    pub(crate) fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) fn numbers(self) -> impl Iterator<Item = usize> {
        (0..TAG_COUNT)
            .filter(move |&index| self.intersects(Self::single(index)))
            .map(|index| index + 1)
    }

    pub(crate) fn parse(numbers: &str) -> Option<Self> {
        let mut mask = 0;
        for number in numbers.split('|') {
            let number = number.trim().parse::<usize>().ok()?;
            if !(1..=TAG_COUNT).contains(&number) {
                return None;
            }
            mask |= Self::single(number - 1).0;
        }
        Some(Self(mask))
    }

    pub(crate) fn toggle(self, other: Self) -> Self {
        let mask = self.0 ^ other.0;
        if mask == 0 { self } else { Self(mask) }
    }
}

#[cfg(test)]
mod tests {
    use super::TagSet;

    #[test]
    fn toggling_matches_windows_on_any_visible_tag() {
        let first = TagSet::FIRST;
        let third = TagSet::single(2);
        let view = first.toggle(third);

        assert_eq!(view.first(), 0);
        assert!(view.intersects(first));
        assert!(view.intersects(third));
        assert!(!view.intersects(TagSet::single(1)));
        assert_eq!(view.toggle(first), third);
        assert_eq!(view.toggle(first).first(), 2);
    }

    #[test]
    fn the_final_active_tag_cannot_be_removed() {
        let tag = TagSet::single(8);
        assert_eq!(tag.toggle(tag), tag);
    }
}
