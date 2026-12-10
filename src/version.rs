/// Parses a release tag or version string like "v0.3.1", "0.3.1-rc.1" or
/// "0.3" into a (major, minor, patch) tuple. Non-numeric or missing parts
/// become 0.
pub fn parse_version(s: &str) -> (u32, u32, u32) {
    let clean = s.trim().trim_start_matches('v');
    let mut parts = clean
        .split(['.', '-'])
        .map(|p| p.parse::<u32>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// True when `candidate` is a strictly newer version than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    parse_version(candidate) > parse_version(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_detects_newer() {
        assert!(is_newer_version("0.3.0", "0.2.3"));
        assert!(is_newer_version("0.2.4", "0.2.3"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(!is_newer_version("0.2.3", "0.2.3"));
        assert!(!is_newer_version("0.2.2", "0.2.3"));
        assert!(is_newer_version("v0.3.0", "0.2.3"));
    }
}
