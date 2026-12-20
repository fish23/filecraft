//! `cargo xtask release-audit`: properties of the sources that release requirements ask for.
//!
//! - no network or telemetry package in the dependency graph (FC-ARC-05);
//! - no OS-specific `cfg` outside `filecraft-platform` (FC-ARC-07);
//! - no colour written into the interfaces; colours come from the theme (FC-THM-01);
//! - the licence texts are there (FC-ARC-09);
//! - nothing offers dragging files out to other windows, which 1.0 does not do (FC-UX-05).

/// Packages of `Cargo.lock` that would give the program a network client or server.
pub fn network_packages(lock: &str) -> Vec<String> {
    // `mio` is not listed: crossterm waits for terminal events with it, and without `socket2`
    // or a protocol package the program has no network client.
    const NETWORK: &[&str] = &[
        "async-std",
        "attohttpc",
        "curl",
        "curl-sys",
        "h2",
        "hickory-resolver",
        "hyper",
        "isahc",
        "native-tls",
        "openssl",
        "openssl-sys",
        "quinn",
        "reqwest",
        "rustls",
        "sentry",
        "socket2",
        "surf",
        "tokio",
        "tungstenite",
        "ureq",
    ];
    lock.lines().filter_map(|l| l.strip_prefix("name = \"")?.strip_suffix('"')).filter(|n| NETWORK.contains(n)).map(str::to_owned).collect()
}

/// The lines before the file's test module (by convention the last item).
fn code_lines(source: &str) -> impl Iterator<Item = (usize, &str, &str)> {
    let mut prev = "";
    let mut lines = source.lines().enumerate().peekable();
    std::iter::from_fn(move || {
        let (i, line) = lines.next()?;
        if line.trim() == "#[cfg(test)]" && lines.peek().is_some_and(|(_, l)| l.trim_start().starts_with("mod ")) {
            return None;
        }
        let before = std::mem::replace(&mut prev, line);
        Some((i + 1, line.split("//").next().unwrap_or(""), before))
    })
}

/// Line numbers with an OS condition outside test code.
pub fn os_cfg_lines(source: &str) -> Vec<usize> {
    code_lines(source)
        .filter(|(_, code, _)| {
            (code.contains("cfg(") || code.contains("cfg!(") || code.contains("cfg_attr("))
                && ["target_os", "unix", "windows", "target_family"].iter().any(|w| code.contains(w))
        })
        .map(|(n, _, _)| n)
        .collect()
}

/// Line numbers with a literal colour, unless the line before says `colour-audit: allow (…)`.
pub fn colour_literal_lines(source: &str) -> Vec<usize> {
    const NAMED: &[&str] =
        &["Color32::WHITE", "Color32::BLACK", "Color32::RED", "Color32::GREEN", "Color32::BLUE", "Color32::YELLOW", "Color32::GRAY"];
    let literal = |code: &str, call: &str| {
        code.match_indices(call).any(|(at, _)| code[at + call.len()..].trim_start().starts_with(|c: char| c.is_ascii_digit()))
    };
    code_lines(source)
        .filter(|(_, code, before)| {
            !before.trim_start().starts_with("// colour-audit: allow (")
                && (NAMED.iter().any(|n| code.contains(n))
                    || ["Color32::from_rgb(", "Color32::from_rgba_unmultiplied(", "Color32::from_gray(", "Color::Rgb(", "Color::Indexed("]
                        .iter()
                        .any(|c| literal(code, c)))
        })
        .map(|(n, _, _)| n)
        .collect()
}

/// Line numbers that start a process (`Command::new`) outside test code (SPEC §17.4: only the
/// launcher of `filecraft-platform` and the Git runner of `filecraft-git` may).
pub fn process_spawn_lines(source: &str) -> Vec<usize> {
    code_lines(source).filter(|(_, code, _)| code.contains("Command::new(")).map(|(n, _, _)| n).collect()
}

/// Line numbers that start a drag of data or promise one (FC-UX-05): the drag-and-drop calls of
/// egui and the X11/Wayland sources, and texts that speak of it.
pub fn drag_out_lines(source: &str) -> Vec<usize> {
    const CALLS: &[&str] =
        &["dnd_set_drag_payload", "dnd_drag_source", "set_dragged_id(", "XdndSelection", "wl_data_source", "create_data_source", "start_drag("];
    code_lines(source)
        .filter(|(_, code, _)| {
            let lower = code.to_lowercase();
            CALLS.iter().any(|c| code.contains(c))
                || code.contains('"')
                    && ["drag and drop", "drag-and-drop", "drag files", "drag & drop", "drag to another"].iter().any(|t| lower.contains(t))
        })
        .map(|(n, _, _)| n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_out_is_found_as_a_call_and_as_a_promise() {
        let src = "// drag and drop\nresp.dnd_set_drag_payload(x);\nlet a = r.dragged();\nui.label(\"Drag files to another window\");\nlet b = egui::DragValue::new(&mut n);\n";
        assert_eq!(drag_out_lines(src), [2, 4]);
    }

    #[test]
    fn network_packages_are_found_by_name() {
        let lock = "[[package]]\nname = \"serde\"\n\n[[package]]\nname = \"reqwest\"\n\n[[package]]\nname = \"rustls\"\nversion = \"1\"\n";
        assert_eq!(network_packages(lock), ["reqwest", "rustls"]);
    }

    #[test]
    fn process_starts_are_found_outside_comments_and_tests() {
        let src = "// std::process::Command::new(\"x\")\nlet c = std::process::Command::new(p);\nuse std::process::Command;\nlet d = Command::new(\"git\");\n#[cfg(test)]\nmod tests {\n    fn t() { Command::new(\"sh\"); }\n}\n";
        assert_eq!(process_spawn_lines(src), [2, 4]);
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
