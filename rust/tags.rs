use crate::common::types::{MAX_TAGS, tag_mask};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TagSet(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TagDirection {
    Previous,
    Next,
}

impl TagSet {
    pub(crate) const FIRST: Self = Self(1);

    pub(crate) fn single(index: usize) -> Self {
        assert!(index < MAX_TAGS);
        Self(1 << index)
    }

    pub(crate) const fn first(self) -> usize {
        self.0.trailing_zeros() as usize
    }

    pub(crate) const fn bits(self) -> u32 {
        self.0
    }

    pub(crate) fn from_bits(bits: u32) -> Option<Self> {
        let masked = bits & tag_mask(MAX_TAGS as u32);
        (masked != 0).then_some(Self(masked))
    }

    pub(crate) fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) fn numbers(self) -> impl Iterator<Item = usize> {
        (0..MAX_TAGS)
            .filter(move |&index| self.intersects(Self::single(index)))
            .map(|index| index + 1)
    }

    pub(crate) fn parse(numbers: &str) -> Option<Self> {
        let mut mask = 0;
        for number in numbers.split('|') {
            let number = number.trim().parse::<usize>().ok()?;
            if !(1..=MAX_TAGS).contains(&number) {
                return None;
            }
            mask |= Self::single(number - 1).0;
        }
        Some(Self(mask))
    }

    pub(crate) fn within(self, count: usize) -> bool {
        self.0 & !tag_mask(count as u32) == 0
    }

    pub(crate) fn restrict(self, count: usize) -> Self {
        let remaining = self.0 & tag_mask(count as u32);
        if remaining == 0 {
            Self::single(count - 1)
        } else {
            Self(remaining)
        }
    }

    pub(crate) fn shift(
        self,
        direction: TagDirection,
        count: usize,
        last: usize,
        wrap: bool,
    ) -> Option<Self> {
        let mask = match direction {
            TagDirection::Previous if wrap && self.0 == 1 => 1 << (last - 1),
            TagDirection::Previous => self.0 >> 1,
            TagDirection::Next if wrap && self.first() + 1 >= last => 1,
            TagDirection::Next => (self.0 << 1) & tag_mask(count as u32),
        };
        (mask != 0 && mask != self.0).then_some(Self(mask))
    }

    pub(crate) fn all(count: usize) -> Self {
        Self(tag_mask(count.clamp(1, MAX_TAGS) as u32))
    }

    pub(crate) fn is_single(self) -> bool {
        self.0.count_ones() == 1
    }

    pub(crate) fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) fn difference(self, other: Self) -> Option<Self> {
        let mask = self.0 & !other.0;
        (mask != 0).then_some(Self(mask))
    }

    pub(crate) fn remap(self, map: &[usize; MAX_TAGS]) -> Self {
        let mut mask = 0u32;
        for (src_idx, &dst_num) in map.iter().enumerate() {
            if self.intersects(Self::single(src_idx)) && (1..=MAX_TAGS).contains(&dst_num) {
                mask |= Self::single(dst_num - 1).0;
            }
        }
        if mask == 0 { self } else { Self(mask) }
    }

    pub(crate) fn toggle(self, other: Self) -> Self {
        let mask = self.0 ^ other.0;
        if mask == 0 { self } else { Self(mask) }
    }
}

#[cfg(test)]
mod tests {
    use super::{TagDirection, TagSet};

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

    #[test]
    fn numbered_tags_use_all_31_bits_below_the_scratchpad_bit() {
        let tags = TagSet::parse("1|16|31").unwrap();
        assert!(tags.within(31));
        assert!(!tags.within(30));
        assert_eq!(tags.numbers().collect::<Vec<_>>(), [1, 16, 31]);
        assert!(TagSet::parse("0").is_none());
        assert!(TagSet::parse("32").is_none());
    }

    #[test]
    fn shifting_preserves_multi_tag_views_and_wraps_at_the_configured_limit() {
        let view = TagSet::parse("2|4").unwrap();
        assert_eq!(
            view.shift(TagDirection::Previous, 5, 5, false),
            TagSet::parse("1|3")
        );
        assert_eq!(
            view.shift(TagDirection::Next, 5, 5, false),
            TagSet::parse("3|5")
        );
        let highest = TagSet::single(30);
        assert_eq!(highest.shift(TagDirection::Next, 31, 31, false), None);
        assert_eq!(
            highest.shift(TagDirection::Next, 31, 31, true),
            Some(TagSet::FIRST)
        );
        assert_eq!(
            TagSet::FIRST.shift(TagDirection::Previous, 31, 31, true),
            Some(highest)
        );
    }
}
