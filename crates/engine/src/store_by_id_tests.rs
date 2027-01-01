// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is kept by id is what a map would keep (`store_by_id.rs`).

use std::collections::BTreeMap;

use mailcraft_model::Id;
use proptest::prelude::*;

use super::ById;

proptest! {
    #[test]
    fn it_does_what_a_map_does(start in proptest::collection::vec((0u64..5000, any::<u8>()), 0..60), ops in proptest::collection::vec((any::<bool>(), 0u64..5000, any::<u8>()), 0..80)) {
        let mut map: BTreeMap<Id, u8> = start.iter().copied().collect();
        let mut by_id: ById<u8> = start.into_iter().collect();
        for (put, id, n) in ops {
            // (Half of them at one that is there.)
            let id = if n % 2 == 0 { map.range(id..).next().map_or(id, |(id, _)| *id) } else { id };
            if put {
                prop_assert_eq!(by_id.insert(id, n), map.insert(id, n));
            } else {
                prop_assert_eq!(by_id.remove(&id), map.remove(&id));
            }
            prop_assert_eq!(by_id.get(&id), map.get(&id));
            if let (Some(a), Some(b)) = (by_id.get_mut(&id), map.get_mut(&id)) {
                (*a, *b) = (a.wrapping_add(1), b.wrapping_add(1));
            }
        }
        prop_assert!(by_id.iter().eq(map.iter()));
        prop_assert!(by_id.keys().eq(map.keys().copied()) && by_id.values().eq(map.values()));
    }
}
