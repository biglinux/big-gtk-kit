// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Text / number formatting helpers shared across BigLinux GTK apps.

/// Format a byte count in decimal units, e.g. `3.4 MB`, `12 GB`, `512 B`,
/// with the decimal mark of the person's language (`3,4 MB` in `pt_BR`): the
/// units a phone, a box or a carrier shows, 1 kB being 1000 bytes.
///
/// The file managers' style: a second decimal place on a number over ten adds
/// nothing a person reads, so it is dropped there. Shared by every product that
/// shows a file or disk size, so one file rounds one way.
#[must_use]
pub fn file_size(bytes: u64) -> String {
    size_with_mark(bytes, big_os_kit::decimal_mark())
}

/// The name of `content_type` in the person's language, as a file manager
/// shows it: the shared-mime-info comment, else GIO's description.
#[must_use]
pub fn file_type_name(content_type: &str) -> String {
    let mut data_dirs = vec![gtk::glib::user_data_dir()];
    data_dirs.extend(gtk::glib::system_data_dirs());
    big_os_kit::mime_comment::translated_comment(
        content_type,
        &gtk::glib::language_names(),
        &data_dirs,
    )
    .unwrap_or_else(|| gtk::gio::content_type_get_description(content_type).to_string())
}

/// A transfer rate in the units of [`file_size`], `1,2 MB/s` in `pt_BR`.
#[must_use]
pub fn data_rate(bytes_per_second: u64) -> String {
    rate_with_mark(bytes_per_second, big_os_kit::decimal_mark())
}

fn rate_with_mark(bytes_per_second: u64, mark: char) -> String {
    format!("{}/s", size_with_mark(bytes_per_second, mark))
}

fn size_with_mark(bytes: u64, mark: char) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "sizes are displayed with at most one decimal"
    )]
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 1;
    // The unit is chosen by the number as shown: 999 600 bytes is 999.6 kB,
    // which reads 1.0 MB rather than 1000 kB.
    while value.round() >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    let tenths = (value * 10.0).round();
    if tenths < 100.0 {
        format!("{:.1} {}", tenths / 10.0, UNITS[unit]).replacen(
            '.',
            mark.encode_utf8(&mut [0; 4]),
            1,
        )
    } else {
        format!("{:.0} {}", value.round(), UNITS[unit])
    }
}

/// `value` to one decimal place with the decimal mark of the person's language,
/// `628,0` in `pt_BR`: the number of a rate, which keeps the units of its place.
#[must_use]
pub fn one_decimal(value: f64) -> String {
    decimal_with_mark(value, big_os_kit::decimal_mark())
}

fn decimal_with_mark(value: f64, mark: char) -> String {
    format!("{value:.1}").replacen('.', mark.encode_utf8(&mut [0; 4]), 1)
}

/// `seconds` as a player or a timer shows them: `4:05` under an hour,
/// `1:02:03` from one. The caller decides how a fraction rounds.
#[must_use]
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// `folder` with the home folder `home` written as `~`, as a person reads a
/// place: `~` for the home folder itself, `~/Documents` inside it, the whole
/// path elsewhere. A home of `/` abbreviates nothing, or every path would
/// read as inside it.
#[must_use]
pub fn home_relative(folder: &std::path::Path, home: &std::path::Path) -> String {
    let inside = (home != std::path::Path::new("/"))
        .then(|| folder.strip_prefix(home).ok())
        .flatten();
    match inside {
        Some(inside) if inside.as_os_str().is_empty() => "~".to_owned(),
        Some(inside) => format!("~/{}", inside.display()),
        None => folder.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values computed by hand: the byte count over 1000 per unit,
    /// rounded to the places shown; 439 545 bytes is the 440 kB the design
    /// mockups show.
    #[test]
    fn size_rounds_in_decimal_units() {
        for (bytes, mark, shown) in [
            (999, ',', "999 B"),
            (1_000, ',', "1,0 kB"),
            (2_355, ',', "2,4 kB"),
            (9_949, ',', "9,9 kB"),
            (9_960, ',', "10 kB"),
            (439_545, ',', "440 kB"),
            (999_400, ',', "999 kB"),
            (999_600, ',', "1,0 MB"),
            (1_000_000, ',', "1,0 MB"),
            (3_000_000, '.', "3.0 MB"),
            (999_999_999, '.', "1.0 GB"),
            (u64::MAX, '.', "18446744 TB"),
        ] {
            assert_eq!(size_with_mark(bytes, mark), shown, "{bytes} bytes");
        }
    }

    #[test]
    fn rate_reads_in_decimal_units() {
        assert_eq!(rate_with_mark(0, ','), "0 B/s");
        assert_eq!(rate_with_mark(1_200_000, ','), "1,2 MB/s");
    }

    #[test]
    fn rate_number_takes_mark() {
        assert_eq!(decimal_with_mark(628.04, ','), "628,0");
        assert_eq!(decimal_with_mark(1.56, '.'), "1.6");
        assert_eq!(decimal_with_mark(12.0, ','), "12,0");
    }

    #[test]
    fn clock_shows_hours_only_past_one() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65), "1:05");
        assert_eq!(clock(3599), "59:59");
        assert_eq!(clock(3600), "1:00:00");
        assert_eq!(clock(3723), "1:02:03");
    }

    #[test]
    fn home_written_as_tilde() {
        use std::path::Path;
        let home = Path::new("/home/ana");
        let shown = |folder: &str| home_relative(Path::new(folder), home);
        assert_eq!(shown("/home/ana"), "~");
        assert_eq!(shown("/home/ana/Documentos/notas"), "~/Documentos/notas");
        assert_eq!(shown("/home/anabela"), "/home/anabela");
        assert_eq!(shown("/etc"), "/etc");
        assert_eq!(home_relative(Path::new("/etc"), Path::new("/")), "/etc");
    }
}
