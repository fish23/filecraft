//! `cargo xtask release-audit`: properties of the sources that release requirements ask for.
//!
//! - no network or telemetry package in the dependency graph (FC-ARC-05);
//! - no OS-specific `cfg` outside `filecraft-platform` (FC-ARC-07);
//! - no colour written into the interfaces; colours come from the theme (FC-THM-01);
//! - the licence texts are there (FC-ARC-09).

/// Packages of `Cargo.lock` that would give the program a network client or server.
pub fn network_packages(_lock: &str) -> Vec<String> {
    Vec::new()
}

/// Line numbers with an OS condition outside test code.
pub fn os_cfg_lines(_source: &str) -> Vec<usize> {
    Vec::new()
}

/// Line numbers with a literal colour, unless the line before says `colour-audit: allow (…)`.
pub fn colour_literal_lines(_source: &str) -> Vec<usize> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_packages_are_found_by_name() {
        let lock = "[[package]]\nname = \"serde\"\n\n[[package]]\nname = \"reqwest\"\n\n[[package]]\nname = \"rustls\"\nversion = \"1\"\n";
        assert_eq!(network_packages(lock), ["reqwest", "rustls"]);
    }

    #[test]
    fn os_conditions_are_found_outside_comments_and_tests() {
        let src = "// cfg(unix)\n#[cfg(target_os = \"linux\")]\nfn a() {}\nif cfg!(windows) {}\n#[cfg(feature = \"x\")]\n#[cfg(test)]\nmod tests {\n    #[cfg(unix)]\n    fn t() {}\n}\n";
        assert_eq!(os_cfg_lines(src), [2, 4]);
    }

    #[test]
    fn literal_colours_are_found_unless_justified() {
        let src = "let a = Color32::from_rgb(1, 2, 3);\n// colour-audit: allow (image tint)\nlet b = Color32::WHITE;\nlet c = Color::Rgb(9, 9, 9);\nlet d = Color32::from_rgb(c.0, c.1, c.2);\nlet e = p.text;\n";
        assert_eq!(colour_literal_lines(src), [1, 4]);
    }
}
