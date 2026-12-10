//! Where a session runs and what it may do. Derived from the server/host configuration, never
//! from a request payload (FC-SEC-04).

use std::path::PathBuf;

use filecraft_model::{ErrorCode, FcError};
use filecraft_platform::{Root, path_to_raw};

use crate::catalog::{CommandSpec, Scope};

pub struct Context {
    pub(crate) headless: bool,
    pub(crate) allow_write: bool,
    pub(crate) allow_launch: bool,
    pub(crate) owner: bool,
    /// Listing runs in background workers and completes through [`crate::Engine::pump`].
    pub(crate) asynchronous: bool,
    /// Automation (CLI/MCP with roots): no configuration changes, paths confined.
    pub(crate) automation: bool,
    /// `None`: interactive user, unrestricted paths. `Some`: automation roots.
    pub(crate) read_roots: Option<Vec<Root>>,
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
}

impl Context {
    /// Makes this a restricted session (ADDON Access Policy). Only a launcher calls this, with a
    /// policy resolved from its own argv; nothing in a request can reach it (FC-AP-04).
    pub fn with_access(mut self, policy: std::sync::Arc<crate::access::AccessPolicy>) -> Context {
        self.access = Some(policy);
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

    pub fn with_spool_dir(mut self, dir: PathBuf) -> Context {
        self.spool_dir = Some(dir);
        self
    }

    /// Keeps a crash journal for multi-step operations in `dir`.
    pub fn with_journal_dir(mut self, dir: PathBuf) -> Context {
        self.journal_dir = Some(dir);
        self
    }

    pub(crate) fn home_trash(&self) -> Option<PathBuf> {
        self.trash_dir.clone().or_else(|| {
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
            owner: true,
            asynchronous: false,
            automation: false,
            read_roots: None,
            trash_dir: None,
            journal_dir: None,
            parent_row: false,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
        }
    }

    /// Automation without any root: reads nothing, writes nothing.
    pub fn read_only_automation() -> Context {
        Context {
            headless: true,
            allow_write: false,
            allow_launch: false,
            owner: false,
            asynchronous: false,
            automation: true,
            read_roots: Some(Vec::new()),
            trash_dir: None,
            journal_dir: None,
            parent_row: false,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
        }
    }

    /// Automation confined to explicit roots (FC-SEC-01): both lists empty is refused.
    pub fn automation(read: Vec<PathBuf>, write: Vec<PathBuf>) -> Result<Context, FcError> {
        if read.is_empty() && write.is_empty() {
            return Err(FcError::new(ErrorCode::PolicyDenied, "automation needs explicit read/write roots"));
        }
        let roots = read.iter().map(|p| Root::open(&path_to_raw(p))).collect::<Result<Vec<_>, _>>()?;
        Ok(Context {
            headless: true,
            allow_write: !write.is_empty(),
            allow_launch: false,
            owner: false,
            asynchronous: false,
            automation: true,
            read_roots: Some(roots),
            trash_dir: None,
            journal_dir: None,
            parent_row: false,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
        })
    }

    /// Interactive desktop session (FC.04 host).
    pub fn desktop() -> Context {
        Context {
            headless: false,
            allow_write: true,
            allow_launch: false,
            owner: true,
            asynchronous: true,
            automation: false,
            read_roots: None,
            trash_dir: None,
            journal_dir: None,
            parent_row: true,
            archive_limits: filecraft_vfs::ArchiveLimits::default(),
            spool_dir: None,
            zip_write: false,
            config_dir: None,
            state_dir: None,
            access: None,
        }
    }

    /// Whether a command may run here; the order makes the most specific reason win.
    pub(crate) fn check(&self, spec: &CommandSpec) -> Result<(), FcError> {
        if spec.ui_only && self.headless {
            return Err(FcError::new(ErrorCode::UnsupportedContext, format!("{} needs a user interface", spec.id)));
        }
        let denied = match spec.scope {
            Scope::Write => !self.allow_write,
            Scope::Launch => !self.allow_launch,
            Scope::Owner => !self.owner,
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
