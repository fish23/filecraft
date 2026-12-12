//! SSH addresses (SPEC §17.4). Validation happens before git runs: nothing that could be read
//! as an option (`-…`), break the quoting of the remote command (`'`, control characters) or
//! select another transport (`://` other than `ssh`, `::`, local paths) gets through.

use crate::{ErrorCode, GitError, RemoteUrl, Result, Transport};

fn invalid(text: &str, why: &str) -> GitError {
    GitError { code: ErrorCode::InvalidUrl, message: format!("{why}: {text:?}") }
}

fn unsupported(text: &str) -> GitError {
    GitError { code: ErrorCode::UnsupportedTransport, message: format!("only SSH addresses are supported: {text:?}") }
}

fn user_ok(u: &str) -> bool {
    !u.is_empty() && !u.starts_with('-') && u.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn host_ok(h: &str) -> bool {
    if let Some(inner) = h.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
    }
    !h.is_empty() && !h.starts_with('-') && h.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The repository path as it reaches `git-upload-pack '<path>'` on the server.
fn path_ok(p: &str) -> bool {
    let first = p.trim_start_matches('/');
    !first.is_empty() && !first.starts_with('-') && !p.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\'')
}

/// `host[:port]` (`[v6]` keeps its colons); the port is 1–65535.
fn host_port(host_port: &str, text: &str) -> Result<(String, Option<u16>)> {
    let split_at = if host_port.starts_with('[') { host_port.find(']').map(|i| i + 1) } else { host_port.find(':') };
    let (host, port_text) = match split_at {
        Some(i) if i < host_port.len() => (&host_port[..i], Some(&host_port[i..])),
        _ => (host_port, None),
    };
    let port = match port_text {
        None => None,
        Some(p) => {
            let digits = p.strip_prefix(':').filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
            match digits.and_then(|d| d.parse::<u16>().ok()).filter(|&n| n > 0) {
                Some(n) => Some(n),
                None => return Err(invalid(text, "invalid port")),
            }
        }
    };
    if !host_ok(host) {
        return Err(invalid(text, "invalid host"));
    }
    Ok((host.to_owned(), port))
}

fn split_user(authority: &str, text: &str) -> Result<(Option<String>, String)> {
    match authority.split_once('@') {
        Some((user, host)) => {
            if !user_ok(user) {
                return Err(invalid(text, "invalid user"));
            }
            Ok((Some(user.to_owned()), host.to_owned()))
        }
        None => Ok((None, authority.to_owned())),
    }
}

impl RemoteUrl {
    pub fn parse(text: &str) -> Result<RemoteUrl> {
        if text.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return Err(invalid(text, "control character"));
        }
        if let Some(rest) = text.strip_prefix("https://") {
            let (authority, path) = match rest.find('/') {
                Some(at) => (&rest[..at], &rest[at..]),
                None => return Err(invalid(text, "missing repository path")),
            };
            if authority.contains('@') {
                return Err(invalid(text, "credentials in the address are not allowed"));
            }
            let (host, port) = host_port(authority, text)?;
            if !path_ok(path) || path.bytes().any(|b| b == b' ' || b == b'?' || b == b'#') {
                return Err(invalid(text, "invalid repository path"));
            }
            return Ok(RemoteUrl { user: None, host, port, path: path.to_owned(), scp: false, transport: Transport::Https });
        }
        if let Some(rest) = text.strip_prefix("ssh://") {
            let (authority, path) = match rest.find('/') {
                Some(at) => (&rest[..at], &rest[at..]),
                None => return Err(invalid(text, "missing repository path")),
            };
            let (user, rest) = split_user(authority, text)?;
            let (host, port) = host_port(&rest, text)?;
            if !path_ok(path) {
                return Err(invalid(text, "invalid repository path"));
            }
            return Ok(RemoteUrl { user, host, port, path: path.to_owned(), scp: false, transport: Transport::Ssh });
        }
        if text.contains("://") || text.contains("::") || text.starts_with('/') || text.starts_with('.') {
            return Err(unsupported(text));
        }
        // scp form `[user@]host:path`; a `/` before the first `:` makes it a local path (as in git).
        let Some((authority, path)) = text.split_once(':') else { return Err(unsupported(text)) };
        if authority.contains('/') {
            return Err(unsupported(text));
        }
        let (user, host) = split_user(authority, text)?;
        if !host_ok(&host) || host.starts_with('[') {
            return Err(invalid(text, "invalid host"));
        }
        if !path_ok(path) || path.starts_with('/') && path.trim_start_matches('/').is_empty() {
            return Err(invalid(text, "invalid repository path"));
        }
        Ok(RemoteUrl { user, host, port: None, path: path.to_owned(), scp: true, transport: Transport::Ssh })
    }

    /// The address as passed to git (the form the user gave, normalised).
    pub fn to_git_arg(&self) -> String {
        let user = self.user.as_ref().map(|u| format!("{u}@")).unwrap_or_default();
        if self.scp {
            return format!("{user}{}:{}", self.host, self.path);
        }
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        match self.transport {
            Transport::Https => format!("https://{}{port}{}", self.host, self.path),
            Transport::Ssh => format!("ssh://{user}{}{port}{}", self.host, self.path),
        }
    }
}
