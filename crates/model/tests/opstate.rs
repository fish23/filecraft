//! AT-FC-FS-07/08 (state machine part), FC-QA-01: every defined edge of the operation automaton
//! (SPEC §6.1) is allowed and every other pair is rejected.

use filecraft_model::OpState::{
    Cancelled, Cancelling, Committing, Completed, Failed, Partial, Paused, Planning, Queued, Ready, Recovering, RecoveryRequired, Running,
    WaitingDecisionPlanning, WaitingDecisionRunning,
};
use filecraft_model::{ErrorCode, OpState};

const EDGES: &[(OpState, OpState)] = &[
    (Queued, Planning),
    (Queued, Cancelling),
    (Planning, WaitingDecisionPlanning),
    (Planning, Ready),
    (Planning, Cancelling),
    (Planning, Failed),
    (Planning, Partial),
    (Planning, RecoveryRequired),
    (WaitingDecisionPlanning, Planning),
    (WaitingDecisionPlanning, Cancelling),
    (WaitingDecisionPlanning, Failed),
    (Ready, Running),
    (Ready, Cancelling),
    (Ready, Failed),
    (Ready, Partial),
    (Ready, RecoveryRequired),
    (Running, WaitingDecisionRunning),
    (Running, Committing),
    (Running, Cancelling),
    (Running, Failed),
    (Running, Partial),
    (Running, RecoveryRequired),
    (Running, Paused),
    (Paused, Running),
    (Paused, Cancelling),
    (WaitingDecisionRunning, Running),
    (WaitingDecisionRunning, Cancelling),
    (WaitingDecisionRunning, Failed),
    (WaitingDecisionRunning, Partial),
    (WaitingDecisionRunning, RecoveryRequired),
    (Committing, Running),
    (Committing, Completed),
    (Committing, Partial),
    (Committing, RecoveryRequired),
    (Cancelling, Cancelled),
    (Cancelling, Partial),
    (Cancelling, RecoveryRequired),
    (RecoveryRequired, Recovering),
    (Recovering, Completed),
    (Recovering, Partial),
    (Recovering, Failed),
    (Recovering, RecoveryRequired),
];

#[test]
fn every_defined_edge_is_allowed() {
    for &(from, to) in EDGES {
        assert_eq!(from.transition(to), Ok(to), "{from:?} -> {to:?}");
    }
}

#[test]
fn every_other_pair_is_rejected() {
    for &from in OpState::ALL {
        for &to in OpState::ALL {
            if EDGES.contains(&(from, to)) {
                continue;
            }
            let err = from.transition(to).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidTransition, "{from:?} -> {to:?}");
        }
    }
}

#[test]
fn terminal_states_have_no_exit() {
    for s in [Completed, Cancelled, Partial, Failed] {
        assert!(s.is_terminal());
        assert!(OpState::ALL.iter().all(|&to| s.transition(to).is_err()));
    }
    assert!(!RecoveryRequired.is_terminal());
}

#[test]
fn the_list_of_states_is_complete_and_names_are_stable() {
    assert_eq!(OpState::ALL.len(), 15);
    assert_eq!(Paused.as_str(), "paused");
    assert_eq!(WaitingDecisionRunning.as_str(), "waiting_decision_running");
    assert_eq!(RecoveryRequired.as_str(), "recovery_required");
}
