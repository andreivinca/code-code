//! Who works in each Git checkout, so that a branch switch of one never pulls the files
//! out from under an agent at work there: a thread's turn holds its checkout shared, a
//! switch holds it alone. Each is refused at once, with a conflict, while the other
//! holds it; neither waits. Checkouts are told apart by their canonical top folder, so
//! a thread's own worktree is never held by another's turn.

use std::path::PathBuf;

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
}
