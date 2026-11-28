//! Value formatting shared by the download and offline screens.
//!
//! Pure functions only: byte counts, transfer rates, ETAs and one-line progress summaries. They
//! live here so the view models stay about state and these stay trivially testable.

use rustflix_domain::DownloadProgress;

/// Formats a byte count using binary units: `0 B`, `812 KB`, `12.4 GB`.
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.0} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Formats a transfer rate, or an em dash when the rate is unknown.
pub fn format_speed(bytes_per_second: Option<u64>) -> String {
    match bytes_per_second.filter(|speed| *speed > 0) {
        Some(speed) => format!("{}/s", format_bytes(speed)),
        None => "—".to_owned(),
    }
}

/// Formats an ETA, or an em dash when it cannot be estimated.
pub fn format_eta(progress: &DownloadProgress) -> String {
    match progress.eta_seconds() {
        Some(0) | None => "—".to_owned(),
        Some(seconds) if seconds >= 3600 => {
            format!("{}h {:02}m left", seconds / 3600, (seconds % 3600) / 60)
        }
        Some(seconds) if seconds >= 60 => format!("{}m left", seconds / 60),
        Some(seconds) => format!("{seconds}s left"),
    }
}

/// One-line progress summary: `42% · 1.2 GB of 2.9 GB · 3m left`.
pub fn format_progress(progress: &DownloadProgress) -> String {
    let mut parts = Vec::new();
    match progress.fraction() {
        Some(fraction) => parts.push(format!("{:.0}%", fraction * 100.0)),
        None => parts.push("—".to_owned()),
    }
    if let Some(total) = progress.total_bytes {
        parts.push(format!(
            "{} of {}",
            format_bytes(progress.downloaded_bytes),
            format_bytes(total)
        ));
    } else {
        parts.push(format_bytes(progress.downloaded_bytes));
    }
    parts.push(format_eta(progress));
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_and_rate_formatting_is_stable() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(900), "900 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(1024 * 1024 * 3 / 2), "1.5 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024 * 12), "12.0 GB");
        assert_eq!(format_speed(None), "—");
        assert_eq!(format_speed(Some(0)), "—");
        assert_eq!(format_speed(Some(1024 * 1024)), "1.0 MB/s");
    }

    #[test]
    fn progress_and_eta_lines() {
        let mut progress = DownloadProgress::default();
        assert_eq!(format_progress(&progress), "— · 0 B · —");

        progress.downloaded_bytes = 512 * 1024 * 1024;
        progress.total_bytes = Some(2 * 1024 * 1024 * 1024);
        progress.bytes_per_second = Some(8 * 1024 * 1024);
        assert_eq!(
            format_progress(&progress),
            "25% · 512.0 MB of 2.0 GB · 3m left"
        );
        assert_eq!(format_eta(&progress), "3m left");

        let mut long = progress;
        long.downloaded_bytes = 0;
        long.total_bytes = Some(4 * 3600 * 1024);
        long.bytes_per_second = Some(1024);
        assert_eq!(format_eta(&long), "4h 00m left");

        let mut quick = long;
        quick.total_bytes = Some(1024 * 5);
        quick.bytes_per_second = Some(1024);
        assert_eq!(format_eta(&quick), "5s left");
    }
}
