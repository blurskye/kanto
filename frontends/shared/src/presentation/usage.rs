//! The usage words the web, mobile and desktop usage pages share: the time ranges, and how totals
//! and outcomes read.

use kanto_contracts::providers::usage::reporting::{CostTotal, Measurement, Statistics};

/// The ranges, in days, in the order the page lists them.
pub const RANGE_DAYS: [u32; 3] = [1, 7, 30];

/// The name of a range.
pub fn range_label(days: u32) -> &'static str {
    match days {
        1 => "Last 24 hours",
        7 => "Last 7 days",
        _ => "Last 30 days",
    }
}

/// Usage over one day is counted by the hour; longer ranges are counted by the day.
pub fn is_hourly(days: u32) -> bool {
    days <= 1
}

/// A provider-reported count, with how many attempts reported it.
pub fn measured(m: &Measurement) -> String {
    match m.value {
        Some(v) => format!("{v} (reported {}/{})", m.reported, m.attempts),
        None => format!("Unknown (reported {}/{})", m.reported, m.attempts),
    }
}

/// One cost total, with its basis and how many attempts reported it.
pub fn money(c: &CostTotal) -> String {
    format!(
        "{} {:.6} · {:?} · reported {}/{}",
        c.currency,
        c.millionths as f64 / 1_000_000.0,
        c.basis,
        c.reported,
        c.attempts
    )
}

/// How the attempts in a range ended, in the order the page lists them.
pub fn attempt_outcomes(s: &Statistics) -> String {
    format!(
        "{} succeeded / {} failed / {} rejected / {} unknown / {} pending / {} cancelled",
        s.succeeded, s.failed, s.rejected, s.unknown, s.pending, s.cancelled
    )
}
