use fancy_regex::Regex;
use smithay::{
    output::Output,
    utils::{Logical, Rectangle},
};

use crate::common::types::Direction;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MonitorTarget {
    Cycle { backwards: bool },
    Direction(Direction),
    Match(MonitorSpec),
}

#[derive(Clone, Debug)]
pub(crate) struct MonitorSpec {
    name: Option<Regex>,
    make: Option<String>,
    model: Option<String>,
    serial: Option<String>,
}

impl PartialEq for MonitorSpec {
    fn eq(&self, other: &Self) -> bool {
        self.name.as_ref().map(Regex::as_str) == other.name.as_ref().map(Regex::as_str)
            && self.make == other.make
            && self.model == other.model
            && self.serial == other.serial
    }
}

impl MonitorTarget {
    pub(crate) fn parse(input: &str) -> Result<Self, &'static str> {
        match input.to_ascii_lowercase().as_str() {
            "next" => Ok(Self::Cycle { backwards: false }),
            "prev" => Ok(Self::Cycle { backwards: true }),
            _ => match cardinal_direction(input) {
                Some(direction) => Ok(Self::Direction(direction)),
                None => MonitorSpec::parse(input).map(Self::Match),
            },
        }
    }
}

impl MonitorSpec {
    fn parse(input: &str) -> Result<Self, &'static str> {
        let regex = |value: &str| Regex::new(value).map_err(|_| "invalid monitor name pattern");
        let mut spec = Self {
            name: None,
            make: None,
            model: None,
            serial: None,
        };
        if input.is_empty() {
            return Err("monitor selector is empty");
        }
        if !input.contains(':') {
            spec.name = Some(regex(input)?);
        } else {
            for clause in input.split("&&") {
                let Some((key, value)) = clause.split_once(':') else {
                    return Err("invalid monitor selector");
                };
                let value = value.trim();
                match key.trim() {
                    "name" => spec.name = Some(regex(value)?),
                    "make" => spec.make = Some(value.to_owned()),
                    "model" => spec.model = Some(value.to_owned()),
                    "serial" => spec.serial = Some(value.to_owned()),
                    _ => return Err("unknown monitor selector key"),
                }
            }
        }
        Ok(spec)
    }

    pub(crate) fn matches(&self, output: &Output, serial: Option<&str>) -> bool {
        let physical = output.physical_properties();
        self.name
            .as_ref()
            .is_none_or(|name| name.is_match(&output.name()).unwrap_or(false))
            && self.make.as_ref().is_none_or(|make| make == &physical.make)
            && self
                .model
                .as_ref()
                .is_none_or(|model| model == &physical.model)
            && self
                .serial
                .as_deref()
                .is_none_or(|expected| Some(expected) == serial)
    }
}

pub(crate) fn cardinal_direction(input: &str) -> Option<Direction> {
    match input.to_ascii_lowercase().as_str() {
        "left" => Some(Direction::Left),
        "right" => Some(Direction::Right),
        "up" => Some(Direction::Up),
        "down" => Some(Direction::Down),
        _ => None,
    }
}

pub(crate) fn direction_rank(
    source: Rectangle<i32, Logical>,
    candidate: Rectangle<i32, Logical>,
    direction: Direction,
) -> Option<(bool, i64, i64)> {
    let (a, a_width, a_cross, a_span, b, b_width, b_cross, b_span, sign) = match direction {
        Direction::Left | Direction::Right => (
            source.loc.x,
            source.size.w,
            source.loc.y,
            source.size.h,
            candidate.loc.x,
            candidate.size.w,
            candidate.loc.y,
            candidate.size.h,
            if direction == Direction::Right { 1 } else { -1 },
        ),
        Direction::Up | Direction::Down => (
            source.loc.y,
            source.size.h,
            source.loc.x,
            source.size.w,
            candidate.loc.y,
            candidate.size.h,
            candidate.loc.x,
            candidate.size.w,
            if direction == Direction::Down { 1 } else { -1 },
        ),
        _ => return None,
    };
    let twice_center = |start: i32, extent: i32| 2 * i64::from(start) + i64::from(extent);
    let forward = sign * (twice_center(b, b_width) - twice_center(a, a_width));
    if forward <= 0 {
        return None;
    }
    let cross = (twice_center(b_cross, b_span) - twice_center(a_cross, a_span)).abs();
    let non_overlapping = i64::from(a_cross.saturating_add(a_span)) <= i64::from(b_cross)
        || i64::from(b_cross.saturating_add(b_span)) <= i64::from(a_cross);
    Some((non_overlapping, forward, cross))
}

pub(crate) fn opposite(direction: Direction) -> Direction {
    match direction {
        Direction::Left => Direction::Right,
        Direction::Right => Direction::Left,
        Direction::Up => Direction::Down,
        Direction::Down => Direction::Up,
        _ => direction,
    }
}
