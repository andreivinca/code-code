//! Who works in each Git checkout, so that a branch switch of one never pulls the files
//! out from under an agent at work there: a thread's turn holds its checkout shared, a
//! switch holds it alone. Each is refused at once, with a conflict, while the other
//! holds it; neither waits. Checkouts are told apart by their canonical top folder, so
//! a thread's own worktree is never held by another's turn.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use loft_protocol::{ErrorBody, ErrorCode};

/// The checkouts held now, by their top folder.
#[derive(Default)]
pub(crate) struct CheckoutGates {
    held: Mutex<HashMap<PathBuf, Held>>,
}

/// How a checkout is held.
#[derive(Default)]
struct Held {
    /// The turns at work there.
    turns: usize,
    /// Whether its branch is being switched.
    switching: bool,
}

/// A turn's hold on the checkout at `root`, given back when dropped: when the turn ends,
/// however it ends.
pub(crate) struct TurnPass {
    gates: Arc<CheckoutGates>,
    root: PathBuf,
}

/// A branch switch's hold on the checkout at `root`, given back when dropped.
pub(crate) struct SwitchPass {
    gates: Arc<CheckoutGates>,
    root: PathBuf,
}

impl CheckoutGates {
    /// Hold the checkout at `root` for a turn; refused while its branch is switched.
    pub(crate) fn enter_turn(self: &Arc<Self>, root: PathBuf) -> Result<TurnPass, ErrorBody> {
        let mut held = self.lock();
        let gate = held.entry(root.clone()).or_default();
        if gate.switching {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "The branch of the checkout this thread works in is being switched; send again once it is.",
            ));
        }
        gate.turns += 1;
        Ok(TurnPass { gates: self.clone(), root })
    }

    /// Hold the checkout at `root` for a turn the agent started itself, which cannot be
    /// refused: a switch under way finishes first, since Git switches the files at once.
    pub(crate) fn join_turn(self: &Arc<Self>, root: PathBuf) -> TurnPass {
        self.lock().entry(root.clone()).or_default().turns += 1;
        TurnPass { gates: self.clone(), root }
    }

    /// Hold the checkout at `root` alone to switch its branch; refused while a turn
    /// works there or another switch is under way.
    pub(crate) fn enter_switch(
        self: &Arc<Self>,
        root: PathBuf,
    ) -> Result<SwitchPass, ErrorBody> {
        let mut held = self.lock();
        let gate = held.entry(root.clone()).or_default();
        if gate.turns > 0 || gate.switching {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "An agent works in this checkout now; switch its branch once it stops.",
            ));
        }
        gate.switching = true;
        Ok(SwitchPass { gates: self.clone(), root })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Held>> {
        self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Change how `root` is held as `change` says, forgetting it once nothing holds it.
    fn release(&self, root: &PathBuf, change: impl FnOnce(&mut Held)) {
        let mut held = self.lock();
        if let Some(gate) = held.get_mut(root) {
            change(gate);
            if gate.turns == 0 && !gate.switching {
                held.remove(root);
            }
        }
    }
}

impl Drop for TurnPass {
    fn drop(&mut self) {
        self.gates.release(&self.root, |gate| gate.turns -= 1);
    }
}

impl Drop for SwitchPass {
    fn drop(&mut self) {
        self.gates.release(&self.root, |gate| gate.switching = false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A switch waits for no turn and no turn for a switch: each is refused while the
    /// other holds the checkout, and only that checkout.
    #[test]
    fn a_checkout_is_held_by_its_turns_or_by_one_switch() {
        let gates = Arc::new(CheckoutGates::default());
        let (shared, own) = (PathBuf::from("/src/shop"), PathBuf::from("/w/cedar"));
        let first = gates.enter_turn(shared.clone()).unwrap();
        let second = gates.enter_turn(shared.clone()).unwrap();
        let refused = gates.enter_switch(shared.clone()).err();
        assert_eq!(refused.map(|error| error.code), Some(ErrorCode::Conflict));
        drop(gates.enter_switch(own.clone()).unwrap());
        drop(first);
        assert!(gates.enter_switch(shared.clone()).is_err());
        drop(second);

        let switching = gates.enter_switch(shared.clone()).unwrap();
        assert!(gates.enter_turn(shared.clone()).is_err());
        assert!(gates.enter_switch(shared.clone()).is_err());
        drop(gates.enter_turn(own).unwrap());
        drop(switching);
        drop(gates.enter_turn(shared).unwrap());
        assert!(gates.lock().is_empty());
    }
}
