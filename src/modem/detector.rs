use glob::Pattern;
use crate::error::AppError;

/// Detects COM ports that match `port_glob` and are likely USB modems.
///
/// On Windows:
///   - `serialport::available_ports()` returns bare names like "COM3", "COM7"
///   - `port_glob` should be set to "COM*" in your config to match all of them,
///     or "COM3" to pin a specific port
///   - The filesystem glob crate is NOT used here — "COM*" is not a file path
///     on Windows and glob::glob("COM*") will always return nothing
///
/// The glob is applied as a FILTER on top of the enumerated ports, not a fallback.
/// This means only ports whose names match the pattern are returned.
#[tracing::instrument(name = "modem_detect", fields(found_count))]
pub fn detect_modems(port_glob: &str) -> Result<Vec<String>, AppError> {
    let pattern = Pattern::new(port_glob)
        .map_err(|e| AppError::Config(format!("Invalid port_glob '{}': {}", port_glob, e)))?;

    let available = serialport::available_ports()
        .map_err(|e| AppError::Config(format!("Could not enumerate serial ports: {}", e)))?;

    let mut ports: Vec<String> = available
        .into_iter()
        .map(|p| p.port_name)
        .filter(|name| pattern.matches(name))
        .collect();

    // Natural sort: COM3 before COM10
    ports.sort_by(|a, b| {
        let digits = |s: &str| -> u32 {
            s.chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        };
        digits(a).cmp(&digits(b))
    });

    // tracing::Span::current().record("found_count", ports.len());
    // info!("Detected {} port(s) matching '{}': {:?}", ports.len(), port_glob, ports);

    Ok(ports)
}