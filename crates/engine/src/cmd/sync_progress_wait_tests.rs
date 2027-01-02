// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An account that is put in line while a Send/Receive is under way (#1119).

use mailcraft_model::Id;
use mailcraft_model::sync::SyncPhase;

use super::sync_progress::{RunState, SyncProgress};

fn states(progress: &SyncProgress) -> Vec<(Id, RunState)> {
    progress.accounts.iter().map(|row| (row.account, row.state)).collect()
}

#[test]
fn an_account_put_in_line_waits_its_turn_and_joins_a_run_under_way() {
    let mut progress = SyncProgress::default();
    progress.wait(1);
    assert!(progress.accounts.is_empty(), "no run to join");
    progress.begin(&[1, 2]);
    progress.phase(1, SyncPhase::Folders);
    progress.phase(2, SyncPhase::Folders);
    // Back in line, and one that wasn't in the run.
    progress.wait(1);
    progress.wait(3);
    assert_eq!(states(&progress), [(1, RunState::Waiting), (2, RunState::Running), (3, RunState::Waiting)]);
    assert!(progress.skip(1) && progress.leave_out(3));
    progress.end(2, false);
    assert_eq!(states(&progress), [(1, RunState::Skipped), (2, RunState::Done)]);
}
