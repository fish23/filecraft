//! The operation automaton (SPEC §6.1), formalised: every allowed edge is listed, every other
//! transition is an error.
//!
//! Refinements of §6.1: `WaitingDecision` is split by where it was raised, so the automaton knows
//! whether to resume planning or running; `Committing` is per item and returns to `Running` for
//! the next one, so a cancel takes effect before the next item (§6.1 NÁVRH).

use crate::{ErrorCode, FcError};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OpState {
    Queued,
    Planning,
    /// Waiting for a user decision raised while planning; resumes planning.
    WaitingDecisionPlanning,
    Ready,
    Running,
    /// Waiting for a user decision raised while running; resumes running after revalidation.
    WaitingDecisionRunning,
    /// Publishing one item (a commit point); returns to Running for the next item.
    Committing,
    /// Held at a safe checkpoint by the user (FC-FS-10); resumes running or is cancelled.
    Paused,
    Cancelling,
    Completed,
    Cancelled,
    Partial,
    Failed,
    RecoveryRequired,
    Recovering,
}

impl OpState {
    pub const ALL: &'static [OpState] = &[
        OpState::Queued,
        OpState::Planning,
        OpState::WaitingDecisionPlanning,
        OpState::Ready,
        OpState::Running,
        OpState::WaitingDecisionRunning,
        OpState::Committing,
        OpState::Paused,
        OpState::Cancelling,
        OpState::Completed,
        OpState::Cancelled,
        OpState::Partial,
        OpState::Failed,
        OpState::RecoveryRequired,
        OpState::Recovering,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            OpState::Queued => "queued",
            OpState::Planning => "planning",
            OpState::WaitingDecisionPlanning => "waiting_decision_planning",
            OpState::Ready => "ready",
            OpState::Running => "running",
            OpState::WaitingDecisionRunning => "waiting_decision_running",
            OpState::Committing => "committing",
            OpState::Paused => "paused",
            OpState::Cancelling => "cancelling",
            OpState::Completed => "completed",
            OpState::Cancelled => "cancelled",
            OpState::Partial => "partial",
            OpState::Failed => "failed",
            OpState::RecoveryRequired => "recovery_required",
            OpState::Recovering => "recovering",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, OpState::Completed | OpState::Cancelled | OpState::Partial | OpState::Failed)
    }

    fn allowed(self, to: OpState) -> bool {
        use OpState::{
            Cancelled, Cancelling, Committing, Completed, Failed, Partial, Paused, Planning, Queued, Ready, Recovering, RecoveryRequired, Running,
            WaitingDecisionPlanning, WaitingDecisionRunning,
        };
        match self {
            Queued => matches!(to, Planning | Cancelling),
            Planning => matches!(to, WaitingDecisionPlanning | Ready | Cancelling | Failed | Partial | RecoveryRequired),
            WaitingDecisionPlanning => matches!(to, Planning | Cancelling | Failed),
            Ready => matches!(to, Running | Cancelling | Failed | Partial | RecoveryRequired),
            Running => {
                matches!(to, WaitingDecisionRunning | Committing | Paused | Cancelling | Failed | Partial | RecoveryRequired)
            }
            Paused => matches!(to, Running | Cancelling),
            WaitingDecisionRunning => matches!(to, Running | Cancelling | Failed | Partial | RecoveryRequired),
            Committing => matches!(to, Running | Completed | Partial | RecoveryRequired),
            Cancelling => matches!(to, Cancelled | Partial | RecoveryRequired),
            RecoveryRequired => matches!(to, Recovering),
            Recovering => matches!(to, Completed | Partial | Failed | RecoveryRequired),
            Completed | Cancelled | Partial | Failed => false,
        }
    }

    pub fn transition(self, to: OpState) -> Result<OpState, FcError> {
        if self.allowed(to) {
            Ok(to)
        } else {
            Err(FcError::new(ErrorCode::InvalidTransition, format!("operation cannot go from {} to {}", self.as_str(), to.as_str())))
        }
    }
}
