//! Clock times, in the reader's own format.
//!
//! Every surface that prints an hour goes through [`time`] or [`hour`], so one
//! setting (Appearance → Time format) decides between `2:05 PM` and `14:05`
//! everywhere. The choice lives in a static, like `theme::os_reduce_motion`:
//! most of the labels are built by pure helpers that carry no `cx`.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use chrono::{DateTime, Local};

/// How clock times read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeFormat {
    /// Follow the operating system.
    #[default]
    System,
    /// `2:05 PM`.
    Hour12,
    /// `14:05`.
    Hour24,
}

impl TimeFormat {
    pub const ALL: [Self; 3] = [Self::System, Self::Hour12, Self::Hour24];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Hour12 => "12h",
            Self::Hour24 => "24h",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|format| format.as_str() == value)
    }

    /// Whether times read on the 24-hour clock, given what the OS uses.
    fn is_24h(self, os_24h: bool) -> bool {
        match self {
            Self::System => os_24h,
            Self::Hour12 => false,
            Self::Hour24 => true,
        }
    }
}

/// The active preference, as its index in [`TimeFormat::ALL`].
static PREFERENCE: AtomicU8 = AtomicU8::new(0);
/// The OS's clock, cached because asking costs a locale lookup per label.
static OS_24H: AtomicBool = AtomicBool::new(false);

/// Adopt the saved preference. Called wherever the UI preferences land.
pub fn set_preference(format: TimeFormat) {
    PREFERENCE.store(format as u8, Ordering::Relaxed);
}

/// Re-read the OS clock: at launch, and when a window becomes active, which is
/// when a reader who changed the system setting comes back.
pub fn refresh_os_clock() {
    OS_24H.store(crate::platform::os_uses_24h_clock(), Ordering::Relaxed);
}

/// Whether times read on the 24-hour clock right now.
pub fn is_24h() -> bool {
    TimeFormat::ALL[PREFERENCE.load(Ordering::Relaxed) as usize]
        .is_24h(OS_24H.load(Ordering::Relaxed))
}

/// A clock time: `2:05 PM` or `14:05`.
pub fn time(at: &DateTime<Local>) -> String {
    time_in(at, is_24h())
}

/// [`time`] on a named clock.
pub fn time_in(at: &DateTime<Local>, hour24: bool) -> String {
    at.format(if hour24 { "%H:%M" } else { "%-I:%M %p" })
        .to_string()
}

/// A whole hour, for a chart's axis: `2 PM` or `14:00`.
pub fn hour(at: &DateTime<Local>) -> String {
    hour_in(at, is_24h())
}

fn hour_in(at: &DateTime<Local>, hour24: bool) -> String {
    at.format(if hour24 { "%H:00" } else { "%-I %p" }).to_string()
}

/// Whether a POSIX locale (`en_US.UTF-8`) names a region that reads a 12-hour
/// clock. A locale without a region says nothing, so it answers 24-hour.
#[cfg(any(test, not(any(target_os = "macos", windows))))]
pub(crate) fn locale_uses_12h(locale: &str) -> bool {
    const REGIONS: [&str; 14] = [
        "US", "CA", "AU", "NZ", "IN", "PK", "BD", "PH", "MY", "KR", "EG", "SA", "AE", "CO",
    ];
    let tag = locale.split(['.', '@']).next().unwrap_or_default();
    // Canada's French speakers write `14 h 05`.
    !tag.starts_with("fr")
        && tag
            .split(['_', '-'])
            .skip(1)
            .any(|part| REGIONS.contains(&part.to_ascii_uppercase().as_str()))
}

/// Whether a Windows time format picture (`h:mm tt`, `HH:mm`) reads on the
/// 24-hour clock: `H` is the 24-hour hour and `h` the 12-hour one. Text in
/// single quotes is literal (`HH 'h' mm`), so its letters don't count. A
/// picture without an hour says nothing, so it answers 24-hour.
#[cfg(any(test, windows))]
pub(crate) fn windows_format_uses_24h(format: &str) -> bool {
    // A doubled quote stands for one: it closes and reopens the literal, so
    // the split leaves an empty piece and the parity still holds.
    format
        .split('\'')
        .step_by(2)
        .flat_map(str::chars)
        .find(|letter| matches!(letter, 'h' | 'H'))
        != Some('h')
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 9, 8, hour, minute, 0)
            .single()
            .expect("a plain local time")
    }

    #[test]
    fn each_clock_reads_the_way_its_readers_write_it() {
        for (hour, minute, twelve, twenty_four) in [
            (0, 5, "12:05 AM", "00:05"),
            (9, 30, "9:30 AM", "09:30"),
            (12, 0, "12:00 PM", "12:00"),
            (14, 5, "2:05 PM", "14:05"),
        ] {
            assert_eq!(time_in(&at(hour, minute), false), twelve);
            assert_eq!(time_in(&at(hour, minute), true), twenty_four);
        }
        assert_eq!(hour_in(&at(0, 0), false), "12 AM");
        assert_eq!(hour_in(&at(14, 0), false), "2 PM");
        assert_eq!(hour_in(&at(9, 0), true), "09:00");
    }

    #[test]
    fn only_system_follows_the_os() {
        for os in [false, true] {
            assert_eq!(TimeFormat::System.is_24h(os), os);
            assert!(!TimeFormat::Hour12.is_24h(os));
            assert!(TimeFormat::Hour24.is_24h(os));
        }
        assert_eq!(TimeFormat::default(), TimeFormat::System);
    }

    #[test]
    fn the_saved_form_round_trips_and_indexes_all() {
        for (index, format) in TimeFormat::ALL.into_iter().enumerate() {
            assert_eq!(TimeFormat::parse(format.as_str()), Some(format));
            assert_eq!(format as usize, index, "`is_24h` reads it by index");
        }
        assert_eq!(TimeFormat::parse("nonsense"), None);
    }

    #[test]
    fn a_locale_names_its_clock_by_region() {
        for locale in ["en_US.UTF-8", "en-IN", "ko_KR.UTF-8"] {
            assert!(locale_uses_12h(locale), "{locale}");
        }
        for locale in ["en_GB.UTF-8", "de_DE", "fr_CA.UTF-8", "C", "en", ""] {
            assert!(!locale_uses_12h(locale), "{locale}");
        }
    }

    #[test]
    fn a_windows_format_names_its_clock_by_the_hour_letter() {
        for format in ["h:mm tt", "hh:mm tt", "tt h:mm", "h:mm:ss tt", "h.mm"] {
            assert!(!windows_format_uses_24h(format), "{format}");
        }
        for format in ["HH:mm", "H:mm", "H.mm", "HH:mm:ss", "tt H:mm"] {
            assert!(windows_format_uses_24h(format), "{format}");
        }
    }

    #[test]
    fn quoted_text_in_a_windows_format_is_not_an_hour() {
        // French Canada, Bulgarian, and a doubled quote standing for one.
        for format in ["HH 'h' mm", "'h' HH:mm", "H:mm 'ч.'", "'o''h' H:mm"] {
            assert!(windows_format_uses_24h(format), "{format}");
        }
        for format in ["'H' h:mm tt", "h 'H' mm tt", "'O''H' h:mm"] {
            assert!(!windows_format_uses_24h(format), "{format}");
        }
    }

    #[test]
    fn a_windows_format_without_an_hour_reads_24h() {
        for format in ["", "mm:ss", "'h'", "'h:mm"] {
            assert!(windows_format_uses_24h(format), "{format}");
        }
    }
}
