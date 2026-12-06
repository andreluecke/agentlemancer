//! The proleptic-Gregorian calendar as day counts: Howard Hinnant's public-domain
//! `days_from_civil` and `civil_from_days`, the one copy every crate converts dates with.
//!
//! Fixed arithmetic only, no clock and no time zone. `div_euclid`/`rem_euclid` throughout rather
//! than the classic algorithm's hand-written floor division, so every quantity stays `i64`,
//! negative inputs (dates before 1970) floor correctly, and no cast is needed.

/// Days from 1970-01-01 to the civil date `year`-`month`-`day`, negative before it.
///
/// `month` is 1–12 and `day` 1–31; the caller validates them; out-of-range values give a
/// day count that names no real date, never a panic.
#[must_use]
pub const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400); // [0, 399]
    let month_from_march = (month + 9) % 12; // [0, 11]
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1; // [0, 365]
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date `(year, month, day)` that lies `days` days after 1970-01-01 (before it when
/// negative), the inverse of [`days_from_civil`].
#[must_use]
pub const fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097); // [0, 146096]
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365; // [0, 399]
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100); // [0, 365]
    let month_from_march = (5 * day_of_year + 2) / 153; // [0, 11]
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1; // [1, 31]
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    }; // [1, 12]
    let year = year_of_era + era * 400;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{civil_from_days, days_from_civil};

    #[test]
    fn civil_from_days_matches_known_dates() {
        // The zero point, and a handful of dates a calendar can check by eye, both ways.
        let known = [
            (0, (1970, 1, 1)),
            (1, (1970, 1, 2)),
            (-1, (1969, 12, 31)),
            (11_016, (2000, 2, 29)), // a leap day
            (19_908, (2024, 7, 4)),
        ];
        for (days, (year, month, day)) in known {
            assert_eq!(civil_from_days(days), (year, month, day), "{days}");
            assert_eq!(
                days_from_civil(year, month, day),
                days,
                "{year}-{month}-{day}"
            );
        }
    }
}
