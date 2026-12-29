// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which state of an account's permission each of the four moves takes to which: the one rule for
//! the tasks, the rules, the automatic replies and the categories.

use std::collections::HashMap;

use super::Permission::{Asking, Declined, Denied, Given, Needed, Refused, SignInOver};
use super::{Id, Permission};

const ACCOUNT: Id = 1;
const OTHER: Id = 2;

#[test]
fn each_move_takes_the_states_it_may_follow_and_leaves_the_others() {
    let no = |why: &str| Refused(why.to_string());
    // Where it stands, then after: asked, not now, waits again, said no.
    let table: [(Option<Permission>, [Option<Permission>; 4]); 8] = [
        (None, [None, None, None, None]),
        (Some(Given), [Some(Given), Some(Given), Some(Given), Some(Given)]),
        (Some(Needed), [Some(Asking), Some(Declined), Some(Needed), Some(no("new"))]),
        (Some(Asking), [Some(Asking), Some(Declined), Some(Needed), Some(no("new"))]),
        (Some(Declined), [Some(Asking), Some(Declined), Some(Declined), Some(no("new"))]),
        (Some(no("old")), [Some(Asking), Some(no("old")), Some(no("old")), Some(no("old"))]),
        (Some(Denied), [Some(Denied), Some(Denied), Some(Denied), Some(Denied)]),
        (Some(SignInOver(7)), [Some(SignInOver(7)), Some(SignInOver(7)), Some(SignInOver(7)), Some(SignInOver(7))]),
    ];
    let moves: [fn(&mut HashMap<Id, Permission>, Id); 4] =
        [Permission::asked, Permission::not_now, Permission::waits_again, |perm, account| Permission::said_no(perm, account, "new")];
    for (before, after) in &table {
        for (n, (step, after)) in moves.iter().zip(after).enumerate() {
            let mut perm: HashMap<Id, Permission> = HashMap::from([(OTHER, Asking)]);
            perm.extend(before.clone().map(|p| (ACCOUNT, p)));
            step(&mut perm, ACCOUNT);
            assert_eq!(perm.get(&ACCOUNT), after.as_ref(), "move {n} from {before:?}");
            assert_eq!(perm.get(&OTHER), Some(&Asking), "another account's stays as it was");
        }
    }
}
