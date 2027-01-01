//! Who works in each Git checkout, so that a branch switch of one never pulls the files
//! out from under an agent at work there: a thread's turn holds its checkout shared, a
//! switch holds it alone. Each is refused at once, with a conflict, while the other
//! holds it; neither waits. Checkouts are told apart by their canonical top folder, so
//! a thread's own worktree is never held by another's turn.

use std::path::{Path, PathBuf};

use code_code_checkout::Lease;
use loft_protocol::{ErrorBody, ErrorCode};

/// The host and the IDE use the same OS locks, including on linked worktrees.
pub(crate) fn enter_turn(root: PathBuf) -> Result<Lease, ErrorBody> {
    Lease::turn(&root).map_err(|error| {
        ErrorBody::new(ErrorCode::Conflict, format!("Cannot start a turn in {} while switching branches or unable to lock the checkout: {error}", root.display()))
    })
}

/// Reserve this checkout until Git has finished changing the branch.
pub(crate) fn enter_switch(root: PathBuf) -> Result<Lease, ErrorBody> {
    Lease::switch(&root).map_err(|error| {
        ErrorBody::new(ErrorCode::Conflict, format!("Cannot switch branches in {} while an agent works there or the checkout is locked: {error}", root.display()))
    })
}

/// Do `work`, which switches the branch of this checkout, for the agent whose turn holds it
/// as `turn`: refused while another agent works there.
pub(crate) fn switch_in_turn<T>(turn: &Lease, root: &Path, work: impl FnOnce() -> T) -> Result<T, ErrorBody> {
    turn.alone(work).map_err(|error| {
        ErrorBody::new(ErrorCode::Conflict, format!("Cannot switch branches in {} while another agent works there or the checkout is locked: {error}", root.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A switch waits for no turn and no turn for a switch: each is refused while the
    /// other holds the checkout, and only that checkout.
    #[test]
    fn a_checkout_is_held_by_its_turns_or_by_one_switch() {
        let dir = tempfile::tempdir().unwrap();
        let (shared, own) = (dir.path().join("shop"), dir.path().join("cedar"));
        std::fs::create_dir_all(shared.join(".git")).unwrap();
        std::fs::create_dir_all(shared.join(".git/worktrees/cedar")).unwrap();
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join(".git"), "gitdir: ../shop/.git/worktrees/cedar\n").unwrap();
        let first = enter_turn(shared.clone()).unwrap();
        let second = enter_turn(shared.clone()).unwrap();
        let refused = enter_switch(shared.clone()).err();
        assert_eq!(refused.map(|error| error.code), Some(ErrorCode::Conflict));
        drop(enter_switch(own.clone()).unwrap());
        drop(first);
        assert!(enter_switch(shared.clone()).is_err());
        drop(second);

        let switching = enter_switch(shared.clone()).unwrap();
        assert!(enter_turn(shared.clone()).is_err());
        assert!(enter_switch(shared.clone()).is_err());
        drop(enter_turn(own).unwrap());
        drop(switching);
        drop(enter_turn(shared.clone()).unwrap());
        drop(enter_switch(shared).unwrap());
    }

    /// A turn switches the checkout it alone holds, and holds it after, switched or refused.
    #[test]
    fn a_turn_switches_its_checkout_while_no_other_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::create_dir(root.join(".git")).unwrap();
        let turn = enter_turn(root.clone()).unwrap();
        let other_enters = switch_in_turn(&turn, &root, || enter_turn(root.clone()).is_ok()).unwrap();
        assert!(!other_enters, "nobody works there while the branch is switched");
        assert!(enter_switch(root.clone()).is_err(), "the turn still holds it");

        let other = enter_turn(root.clone()).unwrap();
        let refused = switch_in_turn(&turn, &root, || ()).unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
        drop(other);
        assert!(enter_switch(root.clone()).is_err(), "the turn refused still holds it");
        drop(turn);
        drop(enter_switch(root).unwrap());
    }
}
