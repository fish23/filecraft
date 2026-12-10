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
}

impl Context {
    /// Non-interactive CLI run by the user: no UI, no launching (FC-OPEN-05), writes allowed.
    pub fn headless_cli() -> Context {
        Context { headless: true, allow_write: true, allow_launch: false, owner: true, asynchronous: false, automation: false, read_roots: None }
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
        })
    }

    /// Interactive desktop session (FC.04 host).
    pub fn desktop() -> Context {
        Context { headless: false, allow_write: true, allow_launch: false, owner: true, asynchronous: true, automation: false, read_roots: None }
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
