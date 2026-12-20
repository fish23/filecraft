//! Structured errors (FC-MOD-05): stable code, message, retryability, operation id, safe details.

use serde_json::{Value, json};

macro_rules! error_codes {
    ($($variant:ident => $name:literal, $retry:literal;)*) => {
        /// Stable error codes shared by GUI, CLI and MCP.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum ErrorCode { $($variant,)* }

        impl ErrorCode {
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$variant,)*];

            pub fn as_str(self) -> &'static str {
                match self { $(ErrorCode::$variant => $name,)* }
            }

            /// Whether repeating the same request may succeed without changing it.
            pub fn retryable(self) -> bool {
                match self { $(ErrorCode::$variant => $retry,)* }
            }

            pub fn from_name(name: &str) -> Option<ErrorCode> {
                match name { $($name => Some(ErrorCode::$variant),)* _ => None }
            }
        }
    };
}

error_codes! {
    InvalidRequest => "invalid_request", false;
    UnknownCommand => "unknown_command", false;
    InvalidParams => "invalid_params", false;
    PolicyDenied => "policy_denied", false;
    UnsupportedContext => "unsupported_context", false;
    Unimplemented => "unimplemented", false;
    Unsupported => "unsupported", false;
    LimitExceeded => "limit_exceeded", false;
    InvalidTransition => "invalid_transition", false;
    StaleGeneration => "stale_generation", true;
    NotFound => "not_found", false;
    NotADirectory => "not_a_directory", false;
    PermissionDenied => "permission_denied", false;
    OutsideRoot => "outside_root", false;
    AlreadyExists => "already_exists", false;
    CrossDevice => "cross_device", false;
    TrashUnavailable => "trash_unavailable", false;
    InsufficientSpace => "insufficient_space", false;
    NoSpace => "no_space", false;
    RecoveryRequired => "recovery_required", false;
    QuotaExceeded => "quota_exceeded", false;
    Conflict => "conflict", false;
    Busy => "busy", true;
    Cancelled => "cancelled", false;
    Io => "io", true;
    // Git mounts (SPEC §17.4, GIT-AUTH-06/07).
    AuthenticationRequired => "authentication_required", false;
    HostKeyUnknown => "host_key_unknown", false;
    HostKeyChanged => "host_key_changed", false;
    CertificateInvalid => "certificate_invalid", false;
    RedirectRefused => "redirect_refused", false;
}

/// A structured error. `details` must not carry raw file contents (FC-SET-03).
#[derive(Clone, PartialEq, Debug)]
pub struct FcError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    pub operation_id: Option<u64>,
    pub details: Value,
    /// The place the error is about (review P2): a structured location, never text in the
    /// message, so the boundary can show it virtual (restricted session) and byte-exact.
    pub subject: Option<crate::Location>,
}

impl FcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        FcError { code, message: message.into(), retryable: code.retryable(), operation_id: None, details: Value::Null, subject: None }
    }

    /// The error is about `loc` (shown by frontends next to the message).
    pub fn with_subject(mut self, loc: crate::Location) -> Self {
        self.subject = Some(loc);
        self
    }

    /// [`FcError::with_subject`] for a local path.
    pub fn at_local(self, path: &[u8]) -> Self {
        self.with_subject(crate::Location::Local(crate::RawPath::from_bytes(path.to_vec())))
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"code": self.code.as_str(), "message": self.message, "retryable": self.retryable});
        if let Some(id) = self.operation_id {
            v["operation_id"] = json!(id);
        }
        if !self.details.is_null() {
            v["details"] = self.details.clone();
        }
        if let Some(s) = &self.subject {
            v["subject"] = s.to_json();
        }
        v
    }
}

impl std::fmt::Display for FcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for FcError {}
