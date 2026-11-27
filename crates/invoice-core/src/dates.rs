//! Calendar dates without time or time zone, and billing periods.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// A pure calendar date. Invoice dates are calendar dates, not instants, so no time-zone
/// conversion can ever shift them to the previous or next day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CalendarDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl CalendarDate {
    pub fn new(year: i32, month: u8, day: u8) -> Option<CalendarDate> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
            return None;
        }
        Some(CalendarDate { year, month, day })
    }

    /// Today's date on the wall clock of the system time zone.
    pub fn today() -> CalendarDate {
        let now = jiff::Zoned::now();
        Self::from_jiff(now.date())
    }

    /// Today's date on the wall clock of `tz` at `instant`.
    pub fn today_in(tz: &jiff::tz::TimeZone, instant: jiff::Timestamp) -> CalendarDate {
        Self::from_jiff(instant.to_zoned(tz.clone()).date())
    }

    /// The local calendar date of a Unix timestamp (system time zone).
    pub fn from_unix_local(secs: i64) -> CalendarDate {
        let ts = jiff::Timestamp::from_second(secs).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        Self::today_in(&jiff::tz::TimeZone::system(), ts)
    }

    fn from_jiff(d: jiff::civil::Date) -> CalendarDate {
        CalendarDate { year: d.year() as i32, month: d.month() as u8, day: d.day() as u8 }
    }

    /// Days since 1970-01-01 (proleptic Gregorian), Howard Hinnant's algorithm.
    fn to_days(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = self.month as i64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }

    fn from_days(z: i64) -> CalendarDate {
        let z = z + 719468;
        let era = if z >= 0 { z } else { z - 146096 } / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        CalendarDate { year: (y + if m <= 2 { 1 } else { 0 }) as i32, month: m as u8, day: d as u8 }
    }

    pub fn add_days(self, days: i64) -> CalendarDate {
        Self::from_days(self.to_days() + days)
    }

    pub fn first_of_month(self) -> CalendarDate {
        CalendarDate { day: 1, ..self }
    }

    pub fn last_of_month(self) -> CalendarDate {
        CalendarDate { day: days_in_month(self.year, self.month), ..self }
    }

    /// `2026-11-26`
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `11/1/2026`
    pub fn us_short(self) -> String {
        format!("{}/{}/{}", self.month, self.day, self.year)
    }

    pub fn parse_iso(s: &str) -> Option<CalendarDate> {
        let p: Vec<&str> = s.split('-').collect();
        if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 {
            return None;
        }
        if !p.iter().all(|x| x.chars().all(|c| c.is_ascii_digit())) {
            return None;
        }
        CalendarDate::new(p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?)
    }

    pub fn parse_us_short(s: &str) -> Option<CalendarDate> {
        let p: Vec<&str> = s.split('/').collect();
        if p.len() != 3 || !(1..=2).contains(&p[0].len()) || !(1..=2).contains(&p[1].len()) || p[2].len() != 4 {
            return None;
        }
        if !p.iter().all(|x| x.chars().all(|c| c.is_ascii_digit())) {
            return None;
        }
        CalendarDate::new(p[2].parse().ok()?, p[0].parse().ok()?, p[1].parse().ok()?)
    }
}

impl fmt::Display for CalendarDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.iso())
    }
}

impl Serialize for CalendarDate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.iso())
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        CalendarDate::parse_iso(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid calendar date {s}")))
    }
}

pub const ENGLISH_MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

/// A billing month, e.g. November 2026.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BillingPeriod {
    pub year: i32,
    pub month: u8,
}

impl BillingPeriod {
    pub fn new(year: i32, month: u8) -> Option<BillingPeriod> {
        ((1..=9999).contains(&year) && (1..=12).contains(&month)).then_some(BillingPeriod { year, month })
    }

    pub fn containing(d: CalendarDate) -> BillingPeriod {
        BillingPeriod { year: d.year, month: d.month }
    }

    /// English month name, independent of the system locale.
    pub fn month_name(self) -> &'static str {
        ENGLISH_MONTHS[self.month as usize - 1]
    }

    pub fn first_day(self) -> CalendarDate {
        CalendarDate { year: self.year, month: self.month, day: 1 }
    }

    pub fn last_day(self) -> CalendarDate {
        self.first_day().last_of_month()
    }

    pub fn next(self) -> BillingPeriod {
        if self.month == 12 {
            BillingPeriod { year: self.year + 1, month: 1 }
        } else {
            BillingPeriod { year: self.year, month: self.month + 1 }
        }
    }

    pub fn previous(self) -> BillingPeriod {
        if self.month == 1 {
            BillingPeriod { year: self.year - 1, month: 12 }
        } else {
            BillingPeriod { year: self.year, month: self.month - 1 }
        }
    }
}

impl fmt::Display for BillingPeriod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.month_name(), self.year)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DateField {
    IssueDate,
    DueDate,
    ServicePeriodStart,
    ServicePeriodEnd,
}

impl DateField {
    pub const ALL: [DateField; 4] = [DateField::IssueDate, DateField::DueDate, DateField::ServicePeriodStart, DateField::ServicePeriodEnd];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InvoiceDates {
    pub issue_date: CalendarDate,
    pub due_date: CalendarDate,
    pub service_period_start: CalendarDate,
    pub service_period_end: CalendarDate,
}

impl InvoiceDates {
    /// Issued on: today. Due by: first day of the next month. Service period: the whole billing month.
    pub fn defaults(period: BillingPeriod, today: CalendarDate) -> InvoiceDates {
        InvoiceDates {
            issue_date: today,
            due_date: period.next().first_day(),
            service_period_start: period.first_day(),
            service_period_end: period.last_day(),
        }
    }

    pub fn get(&self, f: DateField) -> CalendarDate {
        match f {
            DateField::IssueDate => self.issue_date,
            DateField::DueDate => self.due_date,
            DateField::ServicePeriodStart => self.service_period_start,
            DateField::ServicePeriodEnd => self.service_period_end,
        }
    }

    pub fn set(&mut self, f: DateField, v: CalendarDate) {
        match f {
            DateField::IssueDate => self.issue_date = v,
            DateField::DueDate => self.due_date = v,
            DateField::ServicePeriodStart => self.service_period_start = v,
            DateField::ServicePeriodEnd => self.service_period_end = v,
        }
    }

    /// `11/1/2026-11/30/2026`
    pub fn service_period_string(&self) -> String {
        format!("{}-{}", self.service_period_start.us_short(), self.service_period_end.us_short())
    }
}
