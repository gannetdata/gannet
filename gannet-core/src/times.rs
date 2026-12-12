use chrono::{FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};

use crate::rows::BadRows;

pub(crate) type LocalOffset<'a> = &'a dyn Fn(NaiveDateTime) -> FixedOffset;

fn parse_time(text: &str) -> Option<(NaiveDateTime, Option<i32>)> {
    let date = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    let rest = &text[10..];
    if rest.is_empty() {
        return Some((date.and_time(NaiveTime::MIN), None));
    }
    let rest = rest.strip_prefix(['T', ' '])?;
    let (time, offset) = match rest.find(['Z', '+', '-']) {
        Some(at) => (&rest[..at], Some(parse_offset(&rest[at..])?)),
        None => (rest, None),
    };
    let (clock, fraction) = time.split_once('.').unwrap_or((time, ""));
    let clock = NaiveTime::parse_from_str(clock, "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(clock, "%H:%M"))
        .ok()?;
    let microseconds: u32 = format!("{fraction:0<6.6}").parse().ok()?;
    Some((date.and_time(clock).with_nanosecond(microseconds * 1000)?, offset))
}

fn parse_offset(text: &str) -> Option<i32> {
    if text == "Z" {
        return Some(0);
    }
    let sign = if text.starts_with('-') { -1 } else { 1 };
    let digits = text.get(1..)?.replace(':', "");
    let hours: i32 = digits.get(..2)?.parse().ok()?;
    let minutes: i32 = match digits.get(2..4) {
        Some(minutes) => minutes.parse().ok()?,
        None => 0,
    };
    Some(sign * (hours * 3600 + minutes * 60))
}

pub(crate) fn iso(time: NaiveDateTime, offset: i32) -> String {
    let fraction = match time.nanosecond() / 1000 {
        0 => String::new(),
        microseconds => format!(".{microseconds:06}"),
    };
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.abs() / 60;
    format!(
        "{}{fraction}{sign}{:02}:{:02}",
        time.format("%Y-%m-%dT%H:%M:%S"),
        minutes / 60,
        minutes % 60
    )
}

pub(crate) fn full_iso(text: &str) -> String {
    match parse_time(text) {
        Some((time, offset)) => iso(time.with_nanosecond(0).unwrap_or(time), offset.unwrap_or(0)),
        None => text.to_owned(),
    }
}

pub(crate) fn to_utc(text: &str) -> Option<NaiveDateTime> {
    let (time, offset) = parse_time(text)?;
    time.checked_sub_signed(TimeDelta::seconds(offset.unwrap_or(0).into()))
}

pub(crate) fn utc_time(text: &str) -> Result<NaiveDateTime, BadRows> {
    parse_time(text)
        .map(|(time, _)| time)
        .ok_or_else(|| BadRows(format!("not a time: {text}")))
}

pub(crate) fn local_iso(utc: NaiveDateTime, local: LocalOffset) -> String {
    let offset = local(utc).local_minus_utc();
    iso(utc + TimeDelta::seconds(offset.into()), offset)
}
