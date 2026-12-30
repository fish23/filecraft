//! Where a session runs and what it may do. Derived from the server/host configuration, never
//! from a request payload (FC-SEC-04).

use std::path::PathBuf;

use filecraft_model::{ErrorCode, FcError};

use crate::catalog::{CommandSpec, Scope};

pub struct Context {
    pub(crate) headless: bool,
    pub(crate) allow_write: bool,
    pub(crate) allow_launch: bool,
    /// The system opener (`xdg-open`) for documents without a user association (FC-OPEN-02).
    pub(crate) opener: Vec<std::ffi::OsString>,
    pub(crate) owner: bool,
    /// Listing runs in background workers and completes through [`crate::Engine::pump`].
    pub(crate) asynchronous: bool,
    /// Automation (CLI/MCP): no configuration changes, no direct writes, paths confined by its
    /// access policy (the one validator, review P4).
    pub(crate) automation: bool,
    /// The home trash (XDG); overridable for tests and portable setups.
    pub(crate) trash_dir: Option<PathBuf>,
    /// Crash journal directory (FC-FS-07); the apps set `$XDG_STATE_HOME/filecraft/journal`.
    pub(crate) journal_dir: Option<PathBuf>,
    /// Panels show a `..` row the cursor can stand on (TC); the desktop has it, CLI/MCP do not.
    pub(crate) parent_row: bool,
    /// Archive limits (FC-VFS-03, D-27); the depth will come from settings (FC.06).
    pub(crate) archive_limits: filecraft_vfs::ArchiveLimits,
    /// Spool for nested archives; default `$XDG_CACHE_HOME/filecraft/spool`.
    pub(crate) spool_dir: Option<PathBuf>,
    /// Local ZIPs may be changed (D-27): off by default; a setting from FC.06.
    pub(crate) zip_write: bool,
    /// Settings and bookmarks (`$XDG_CONFIG_HOME/filecraft`); `None`: in memory only.
    pub(crate) config_dir: Option<PathBuf>,
    /// Session file (`$XDG_STATE_HOME/filecraft`); `None`: no session persistence.
    pub(crate) state_dir: Option<PathBuf>,
    /// Restricted session (ADDON Access Policy, D-31): set once by the trusted launcher.
    pub(crate) access: Option<std::sync::Arc<crate::access::AccessPolicy>>,
    /// Sandbox session (FC-SB-01, §5a): the panels show only this sandbox; nothing outside it is
    /// reachable and nothing is ever launched (FC-SB-04).
    pub(crate) sandbox: Option<std::sync::Arc<filecraft_sandbox::Shared>>,
    /// The sandbox store the owner reviews, commits and discards in (§5a.4, §5a.7).
    pub(crate) sandbox_store: Option<PathBuf>,
    /// File operations run as background jobs and answer with a handle (`operation.status`,
    /// `cancel`, `resolve_collision`) although listing stays synchronous: MCP (FC-MCP-02).
    pub(crate) background_operations: bool,
    /// `ffmpeg`, for one picture out of a video (FC-VIEW-01); `None`: the one on `PATH`, if any.
    pub(crate) video_tool: Option<PathBuf>,
    /// The local log (FC-SET-03); `None`: none is kept.
    pub(crate) log: Option<std::sync::Arc<filecraft_platform::log::Log>>,
    /// Git mounts (SPEC §17.4): the programs, private directories and cache quota; `None`:
    /// `git.*` answers `unsupported`.
    pub(crate) git: Option<GitSetup>,
}

impl GitSetup {
    /// The user's environment: `git` and `ssh` from `PATH`, `~/.ssh/known_hosts`,
    /// `SSH_AUTH_SOCK`, state in `$XDG_STATE_HOME/filecraft/git`, caches in
    /// `$XDG_CACHE_HOME/filecraft/git`, a 2 GiB quota. A missing program is reported when a mount
    /// is made, not here.
    pub fn from_environment() -> Option<GitSetup> {
        let home = std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())?;
        let xdg =
            |var: &str, fallback: &str| std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback));
        let program = |name: &str| filecraft_platform::find_program(name).unwrap_or_else(|| PathBuf::from(format!("/usr/bin/{name}")));
        Some(GitSetup {
            git: program("git"),
            ssh: program("ssh"),
            known_hosts: home.join(".ssh/known_hosts"),
            identity_agent: std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from).filter(|p| p.is_absolute()),
            state_dir: xdg("XDG_STATE_HOME", ".local/state").join("filecraft/git"),
            cache_dir: xdg("XDG_CACHE_HOME", ".cache").join("filecraft/git"),
            quota_bytes: 2 << 30,
        })
    }
}

/// Everything a Git mount needs from the launcher (SPEC §17.4, D-37).
#[derive(Clone, Debug)]
pub struct GitSetup {
    /// The system `git` (≥ 2.32).
    pub git: PathBuf,
    /// The OpenSSH client.
    pub ssh: PathBuf,
    /// The user's `known_hosts`, only read.
    pub known_hosts: PathBuf,
    /// The user's SSH agent socket (`SSH_AUTH_SOCK`), if any.
    pub identity_agent: Option<PathBuf>,
    /// Private state (empty `HOME`, working directory) for git.
    pub state_dir: PathBuf,
    /// The caches (`<cache_dir>/<mount>.git`).
    pub cache_dir: PathBuf,
    /// Upper bound for all caches; the least recently used unmounted ones go first.
    pub quota_bytes: u64,
}

impl Context {
    /// Makes this a restricted session (ADDON Access Policy). Only a launcher calls this, with a
    /// policy resolved from its own argv; nothing in a request can reach it (FC-AP-04).
    pub fn with_access(mut self, policy: std::sync::Arc<crate::access::AccessPolicy>) -> Context {
        // In a sandbox session the policy bounds the base and, later, the commit (AT-FC-AP-05B);
        // the overlay itself always takes changes (set the sandbox first).
        if self.sandbox.is_none() {
            self.allow_write &= policy.writes_anything();
        }
        self.access = Some(policy);
        self
    }

    /// Makes this a sandbox session (FC-SB-01): only the trusted launcher calls this, with a
    /// sandbox it opened from its own argv. Nothing outside the sandbox is reachable and nothing
    /// is ever launched, whatever else is set (FC-SB-04).
    pub fn with_sandbox(mut self, sandbox: std::sync::Arc<filecraft_sandbox::Shared>) -> Context {
        self.sandbox = Some(sandbox);
        self.allow_launch = false;
        self
    }

    /// The sandbox store (`$XDG_STATE_HOME/filecraft/sandboxes`) for the owner's commands
    /// (`sandbox.list`, `diff`, `validate`, `commit`, `discard`, recovery of a commit).
    pub fn with_sandbox_store(mut self, dir: PathBuf) -> Context {
        self.sandbox_store = Some(dir);
        self
    }

    /// File operations answer with a handle and run in the background (FC-MCP-02); the client
    /// follows them with `operation.status` and may cancel them or answer their questions.
    /// Listings run on the calling thread (tests and tools that cannot pump events).
    pub fn synchronous(mut self) -> Context {
        self.asynchronous = false;
        self
    }

    pub fn with_background_operations(mut self) -> Context {
        self.background_operations = true;
        self
    }

    /// Uses `dir` as the home trash instead of `$XDG_DATA_HOME/Trash`.
    pub fn with_trash_dir(mut self, dir: PathBuf) -> Context {
        self.trash_dir = Some(dir);
        self
    }

    /// Turns the `..` row of panels on or off.
    pub fn with_parent_row(mut self, on: bool) -> Context {
        self.parent_row = on;
        self
    }

    pub fn with_archive_limits(mut self, limits: filecraft_vfs::ArchiveLimits) -> Context {
        self.archive_limits = limits;
        self
    }

    /// Allows changing local ZIP archives (D-27); TAR, TAR.GZ and nested archives stay read-only.
    pub fn with_zip_write(mut self, on: bool) -> Context {
        self.zip_write = on;
        self
    }

    pub fn with_config_dir(mut self, dir: PathBuf) -> Context {
        self.config_dir = Some(dir);
        self
    }

    pub fn with_state_dir(mut self, dir: PathBuf) -> Context {
        self.state_dir = Some(dir);
        self
    }

    /// Lets this session start programs (FC-OPEN-05: a capability of its own, never implied by
    /// read or write access): `opener` opens documents without a user association. A restricted
    /// session never launches, whatever is set here.
    pub fn with_launch(mut self, opener: Vec<std::ffi::OsString>) -> Context {
        self.allow_launch = true;
        self.opener = opener;
        self
    }

    /// Uses this program as `ffmpeg` (tests, portable setups).
    pub fn with_video_tool(mut self, program: PathBuf) -> Context {
        self.video_tool = Some(program);
        self
    }

    /// Keeps the local log; the setting `log.level` says how much (FC-SET-03).
    pub fn with_log(mut self, log: std::sync::Arc<filecraft_platform::log::Log>) -> Context {
        self.log = Some(log);
        self
    }

    pub fn with_spool_dir(mut self, dir: PathBuf) -> Context {
        self.spool_dir = Some(dir);
        self
    }

    /// Keeps a crash journal for multi-step operations in `dir`.
    /// Enables Git mounts with `setup` (SPEC §17.4).
    pub fn with_git(mut self, setup: GitSetup) -> Context {
        self.git = Some(setup);
        self
    }

    pub fn with_journal_dir(mut self, dir: PathBuf) -> Context {
        self.journal_dir = Some(dir);
        self
    }

    pub(crate) fn home_trash(&self) -> Option<PathBuf> {
        self.trash_dir.clone().or_else(|| {
            if filecraft_platform::capabilities().system_trash {
                return Some(PathBuf::from(filecraft_ops::SYSTEM_TRASH));
            }
            let data = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
            Some(data.join("Trash"))
        })
    }

    /// Non-interactive CLI run by the user: no UI, no launching (FC-OPEN-05), writes allowed.
    pub fn headless_cli() -> Context {
        Context {
            headless: true,
            allow_write: true,
            allow_launch: false,
            opener: Vec::new(),
            owner: true,
            asynchronous: false,
            automation: false,
            trash_dir: None,
            journal_dir: None,
            parent_row: false,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
            sandbox: None,
            sandbox_store: None,
            background_operations: false,
            git: None,
            log: None,
            video_tool: None,
        }
    }

    /// Automation (CLI/MCP) confined by `policy` (ADDON Access Policy, `LaunchKind::Automation`):
    /// it reads and writes exactly what the policy grants, no configuration changes, no direct
    /// writes, no launching. There is no automation without a policy.
    pub fn automation(policy: std::sync::Arc<crate::access::AccessPolicy>) -> Result<Context, FcError> {
        if policy.kind() != crate::access::LaunchKind::Automation {
            return Err(FcError::new(ErrorCode::InvalidParams, "an automation context needs an automation access policy"));
        }
        Ok(Context {
            headless: true,
            allow_write: policy.writes_anything(),
            allow_launch: false,
            opener: Vec::new(),
            owner: false,
            asynchronous: false,
            automation: true,
            trash_dir: None,
            journal_dir: None,
            parent_row: false,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: Some(policy),
            sandbox: None,
            sandbox_store: None,
            background_operations: false,
            git: None,
            log: None,
            video_tool: None,
        })
    }

    /// The agent of a sandbox (§5a.4 `sandbox-agent`, FC-SB-08): automation inside one sandbox,
    /// bound by the trusted launcher. It reads and writes the sandbox's merged view only; no
    /// configuration changes, no owner commands, no launching, no host paths, no direct writes.
    pub fn sandbox_agent(sandbox: std::sync::Arc<filecraft_sandbox::Shared>) -> Context {
        Context {
            headless: true,
            allow_write: true,
            allow_launch: false,
            opener: Vec::new(),
            owner: false,
            asynchronous: false,
            automation: true,
            trash_dir: None,
            journal_dir: None,
            parent_row: false,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
            sandbox: Some(sandbox),
            sandbox_store: None,
            background_operations: false,
            git: None,
            log: None,
            video_tool: None,
        }
    }

    /// Interactive desktop session (FC.04 host).
    pub fn desktop() -> Context {
        Context {
            headless: false,
            allow_write: true,
            allow_launch: false,
            opener: Vec::new(),
            owner: true,
            asynchronous: true,
            automation: false,
            trash_dir: None,
            journal_dir: None,
            parent_row: true,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
            sandbox: None,
            sandbox_store: None,
            background_operations: false,
            git: None,
            log: None,
            video_tool: None,
        }
    }

    /// Whether a command may run here; the order makes the most specific reason win.
    pub(crate) fn check(&self, spec: &CommandSpec) -> Result<(), FcError> {
        if spec.ui_only && self.headless {
            return Err(FcError::new(ErrorCode::UnsupportedContext, format!("{} needs a user interface", spec.id)));
        }
        let denied = match spec.scope {
            Scope::Write => !self.allow_write,
            // A restricted session never launches: the program would not be confined (ADDON §137).
            // Nor does a sandbox session, whatever was offered (FC-SB-04).
            Scope::Launch => !self.allow_launch || self.access.is_some() || self.sandbox.is_some(),
            // A sandbox session is the sandbox's writer, never its owner: it neither reviews,
            // commits nor discards itself (§5a.3, §5a.4).
            Scope::Owner => !self.owner || self.sandbox.is_some(),
            Scope::Config => self.automation,
            Scope::Session | Scope::Read | Scope::Ui => false,
        };
        if denied {
            return Err(FcError::new(ErrorCode::PolicyDenied, format!("{} is not allowed in this context", spec.id)));
        }
        if !spec.implemented {
            return Err(FcError::new(ErrorCode::Unimplemented, format!("{} is not implemented yet", spec.id)));
        }
        Ok(())
    }

    pub(crate) fn available(&self, spec: &CommandSpec) -> bool {
        self.check(spec).is_ok()
    }
}
