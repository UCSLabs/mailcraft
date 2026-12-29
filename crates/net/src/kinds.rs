// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a server's mailboxes are for: special-use flags (RFC 6154) first, well-known names second.

use std::collections::{HashMap, HashSet};

use mailcraft_model::{FolderKind, SharedPlace};
use mailcraft_proto::imap::{Mailbox, Namespace, Namespaces};

/// Where the server keeps mailboxes that are not the account's own (RFC 2342): other users'
/// mailboxes shared with it (Dovecot's `shared/alice/INBOX`) and mailboxes everyone shares
/// (`Public/`). Such a mailbox is read like any other folder, in its own subtree, but is never
/// this account's Inbox, Sent Items, Deleted Items or any other standard folder, whatever it is
/// called or flagged.
#[derive(Clone, Debug, Default)]
pub(crate) struct Others {
    /// Each namespace's prefix as the server spells it, with its hierarchy delimiter.
    prefixes: Vec<(String, Option<char>)>,
    /// The account's own namespaces' prefixes, spelt so too: one may lie inside the others'
    /// (`Users/me/` in `Users/`).
    own: Vec<(String, Option<char>)>,
    /// The same and the account's own, each with its prefix as the folders' names here are spelt,
    /// and whose mailboxes it holds.
    holders: Vec<(String, Holds)>,
    /// Some of the server's answer was left out: a mailbox that is in none of these may be
    /// another user's all the same, and one that is in one may be in a longer one left out.
    in_part: bool,
}

/// Whose the mailboxes of a namespace are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    /// Other users', each under its owner's name, a level of its own as this delimiter parts them.
    People(char),
    /// Nobody else's: everyone's, or the account's own.
    Nobodys(Option<char>),
    /// Other users', but the owner can't be read from a name: there are no levels, or the
    /// server says that they are everyone's as well.
    Unsaid(Option<char>),
}

impl Holds {
    fn delimiter(self) -> Option<char> {
        match self {
            Holds::People(d) => Some(d),
            Holds::Nobodys(d) | Holds::Unsaid(d) => d,
        }
    }
}

/// Whose mailbox a folder that isn't the account's own is in.
enum Whose<'n> {
    /// This owner's, as the server spells it; with the folder's path there (empty for the top of
    /// it) and what parts its levels.
    Of(&'n str, &'n str, char),
    /// Nobody else's: everyone's, the account's own, or a level above others' folders.
    Nobodys,
    /// Somebody's perhaps, and whose isn't known.
    Unknown,
}

impl Others {
    /// The namespaces of others in a NAMESPACE answer. One with an empty prefix would take in
    /// every mailbox, and one with the prefix of a personal namespace is the account's own:
    /// neither is told apart.
    pub(crate) fn of(namespaces: &Namespaces) -> Others {
        let told_apart = |ns: &&Namespace| !ns.prefix.is_empty() && !namespaces.personal.iter().any(|own| own.prefix == ns.prefix);
        let prefixes =
            namespaces.other_users.iter().chain(&namespaces.shared).filter(told_apart).map(|ns| (ns.prefix.clone(), ns.delimiter)).collect();
        let name = |ns: &Namespace| mailcraft_proto::imap::decode_utf7(&ns.prefix);
        let everyones = |ns: &Namespace| namespaces.shared.iter().any(|all| all.prefix == ns.prefix);
        let people = namespaces.other_users.iter().filter(told_apart).map(|ns| match ns.delimiter {
            Some(d) if !everyones(ns) => (name(ns), Holds::People(d)),
            d => (name(ns), Holds::Unsaid(d)),
        });
        let peoples = |ns: &Namespace| namespaces.other_users.iter().any(|one| one.prefix == ns.prefix);
        let shared = namespaces.shared.iter().filter(told_apart).filter(|ns| !peoples(ns));
        let personal = namespaces.personal.iter().filter(|ns| !ns.prefix.is_empty());
        let own = personal.clone().map(|ns| (ns.prefix.clone(), ns.delimiter)).collect();
        let holders = people.chain(shared.chain(personal).map(|ns| (name(ns), Holds::Nobodys(ns.delimiter)))).collect();
        Others { prefixes, own, holders, in_part: namespaces.incomplete }
    }

    /// Of a server that refused to say: none is told apart, and whose a folder is isn't known.
    pub(crate) fn unsaid() -> Others {
        Others { in_part: true, ..Others::default() }
    }

    /// Whether `mailbox` is in another's namespace, or is the top of one (`shared` for `shared/`):
    /// the longest namespace it is in decides, as in [`Others::whose`]. The account's own `INBOX`
    /// never is (RFC 3501).
    pub(crate) fn has(&self, mailbox: &Mailbox) -> bool {
        let raw = mailbox.raw.as_str();
        let longest = |list: &[(String, Option<char>)]| {
            list.iter().filter(|(prefix, delimiter)| within(raw, prefix, *delimiter)).map(|(prefix, _)| prefix.len()).max()
        };
        !is_inbox(mailbox) && longest(&self.prefixes).is_some_and(|theirs| longest(&self.own).is_none_or(|own| own <= theirs))
    }

    /// Whose mailbox the folder of the path `name` is in: the level below the namespace of other
    /// users, as the server spells it. Not known from an answer read in part, which may leave out
    /// the namespace that says it; nor where the levels can't be told apart for sure: a server
    /// that parts them with a `.` spells an address across two of them or more.
    fn whose<'n>(&self, name: &'n str) -> Whose<'n> {
        if self.in_part {
            return Whose::Unknown;
        }
        let holder = self.holders.iter().filter(|(prefix, holds)| within(name, prefix, holds.delimiter())).max_by_key(|(prefix, _)| prefix.len());
        let (prefix, d) = match holder {
            Some((prefix, Holds::People(d))) => (prefix, *d),
            Some((_, Holds::Unsaid(_))) => return Whose::Unknown,
            Some((_, Holds::Nobodys(_))) | None => return Whose::Nobodys,
        };
        let rest = name.strip_prefix(prefix.as_str()).unwrap_or_default();
        let rest = rest.strip_prefix(d).unwrap_or(rest);
        if rest.is_empty() {
            return Whose::Nobodys;
        }
        let (owner, path) = rest.split_once(d).unwrap_or((rest, ""));
        let cut = d == '.' && (owner.contains('@') || begins_with_an_address(rest));
        if owner.trim().is_empty() || cut { Whose::Unknown } else { Whose::Of(owner, path, d) }
    }

    /// Where each folder of `plan` that is in another user's mailbox belongs, by its path here:
    /// whose it is, and what it is for there. One folder of a mailbox at most is for each job:
    /// the one the server flags for it, else the first with a well-known name, as [`plan`] gives
    /// the account's own their jobs.
    pub(crate) fn places<'a>(&self, plan: &[(&'a Mailbox, FolderKind)]) -> HashMap<&'a str, SharedPlace> {
        let mut places: HashMap<&str, SharedPlace> = HashMap::new();
        let theirs: Vec<(&Mailbox, &str, &str, char)> = plan
            .iter()
            .filter(|(mailbox, _)| self.has(mailbox))
            .filter_map(|(mailbox, _)| match self.whose(&mailbox.name) {
                Whose::Of(owner, path, d) => Some((*mailbox, owner, path, d)),
                Whose::Nobodys | Whose::Unknown => None,
            })
            .collect();
        for (mailbox, owner, ..) in &theirs {
            places.entry(mailbox.name.as_str()).or_insert_with(|| SharedPlace { owner: owner.to_string(), job: FolderKind::Custom });
        }
        let mut taken: HashSet<(String, FolderKind)> = HashSet::new();
        for by_flag in [true, false] {
            for (mailbox, owner, path, d) in &theirs {
                let job = if by_flag { kind_from_flags(mailbox) } else { kind_named(path, Some(*d)) };
                if let Some(job) = job
                    && !path.is_empty()
                    && let Some(place) = places.get_mut(mailbox.name.as_str())
                    && place.job == FolderKind::Custom
                    // (Two spellings are one owner as the mailbox here compares them: ASCII letters alone.)
                    && taken.insert((owner.trim().to_ascii_lowercase(), job))
                {
                    place.job = job;
                }
            }
        }
        places
    }

    /// Where the folder of the path `name`, one that isn't the account's own, belongs, when it is
    /// none [`Others::places`] has: nobody else's ([`Whose::Nobodys`]); or `None`,
    /// not known ([`Others::whose`]).
    pub(crate) fn place_of(&self, name: &str) -> Option<SharedPlace> {
        match self.whose(name) {
            Whose::Of(owner, ..) => Some(SharedPlace { owner: owner.to_string(), job: FolderKind::Custom }),
            Whose::Nobodys => Some(SharedPlace::default()),
            Whose::Unknown => None,
        }
    }
}

/// Whether an address may begin `path`, whose levels a `.` parts: `team.ops@example.org.Trash` is
/// the Trash of team.ops@example.org, or a folder of team's; nothing says which. Not one whose `@`
/// no address can have there: with a space before it (`bob.Mail @ work`) or in what follows it, or
/// with nothing on one side of it (`bob.@home`).
fn begins_with_an_address(path: &str) -> bool {
    path.split_once('@').is_some_and(|(local, domain)| {
        let first = domain.split('.').next().unwrap_or_default();
        !local.is_empty()
            && !local.ends_with('.')
            && !local.contains(char::is_whitespace)
            && !first.is_empty()
            && !first.contains(char::is_whitespace)
    })
}

/// Whether the mailbox named `raw` is in the namespace of `prefix`, or is its top
/// ([`mailcraft_model::sync::in_namespace`]). A flat namespace (NIL delimiter) takes in every
/// name that begins with its prefix. That errs on the safe side: an account's own mailbox taken for another's only loses a standard job, while
/// another's taken for the account's own could be filled with its sent mail or emptied as its
/// Deleted Items.
fn within(raw: &str, prefix: &str, delimiter: Option<char>) -> bool {
    mailcraft_model::sync::in_namespace(raw, prefix, delimiter)
}

/// Whether the mailbox can be opened at all.
pub(crate) fn selectable(mailbox: &Mailbox) -> bool {
    !mailbox.has_flag("\\Noselect") && !mailbox.has_flag("\\NonExistent")
}

/// Whether the mailbox only shows messages that live in other mailboxes (Gmail's "All Mail",
/// "Starred" and "Important"): downloading it would bring every message twice.
fn is_view(mailbox: &Mailbox) -> bool {
    ["\\All", "\\Flagged", "\\Important"].iter().any(|flag| mailbox.has_flag(flag))
}

pub(crate) fn is_inbox(mailbox: &Mailbox) -> bool {
    mailbox.raw.eq_ignore_ascii_case("INBOX")
}

/// The flags a server marks the mailbox for a standard job with (RFC 6154), and that job;
/// `\Spam` is what older servers wrote for junk before RFC 6154 named it `\Junk`.
const JOBS: [(&str, FolderKind); 6] = [
    ("\\Sent", FolderKind::Sent),
    ("\\Drafts", FolderKind::Drafts),
    ("\\Trash", FolderKind::Deleted),
    ("\\Junk", FolderKind::Junk),
    ("\\Spam", FolderKind::Junk),
    ("\\Archive", FolderKind::Archive),
];

/// The kind the server says the mailbox is.
pub(crate) fn kind_from_flags(mailbox: &Mailbox) -> Option<FolderKind> {
    JOBS.into_iter().find(|(flag, _)| mailbox.has_flag(flag)).map(|(_, kind)| kind)
}

/// Whether the server itself says the mailbox is for `kind`'s job, as [`plan`] gave it: it is
/// the Inbox, or it carries that job's flag. A kind guessed from the name alone is not the
/// server's word.
pub(crate) fn designated(mailbox: &Mailbox, kind: FolderKind) -> bool {
    match kind {
        FolderKind::Inbox => is_inbox(mailbox),
        _ => JOBS.iter().any(|(flag, job)| *job == kind && mailbox.has_flag(flag)),
    }
}

/// The kind a mailbox's name suggests, at the top level or directly under the Inbox (where
/// some servers keep everything).
fn kind_from_name(mailbox: &Mailbox) -> Option<FolderKind> {
    kind_named(&mailbox.name, mailbox.delimiter)
}

/// [`kind_from_name`] of the path `name` in its mailbox, whose levels `delimiter` parts.
fn kind_named(name: &str, delimiter: Option<char>) -> Option<FolderKind> {
    let name = name.trim();
    let under_inbox = delimiter.and_then(|d| {
        let (first, rest) = name.split_once(d)?;
        first.eq_ignore_ascii_case("INBOX").then_some(rest)
    });
    match under_inbox.unwrap_or(name).to_lowercase().as_str() {
        "sent" | "sent items" | "sent messages" | "sent mail" => Some(FolderKind::Sent),
        "drafts" | "draft" => Some(FolderKind::Drafts),
        "trash" | "deleted items" | "deleted messages" => Some(FolderKind::Deleted),
        "junk" | "spam" | "junk email" | "junk e-mail" => Some(FolderKind::Junk),
        "archive" | "archives" => Some(FolderKind::Archive),
        _ => None,
    }
}

/// The name a mailbox is known by here: decoded, and `INBOX` however the server spells it.
pub(crate) fn remote_name(mailbox: &Mailbox) -> String {
    if is_inbox(mailbox) { "INBOX".to_string() } else { mailbox.name.clone() }
}

/// The mailboxes to synchronise, each with what it is for, the Inbox first. Mailboxes that
/// can't be opened and views of other mailboxes are left out (but see [`plan_for`]).
///
/// Every standard kind is given to one mailbox at most: the one a local folder of that kind is
/// already `tied` to (so a folder doesn't change its job because the server grew another
/// candidate), else the one the server flags, else the first with a well-known name.
pub(crate) fn plan<'a>(mailboxes: &'a [Mailbox], tied: &[(&str, FolderKind)]) -> Vec<(&'a Mailbox, FolderKind)> {
    plan_for(mailboxes, tied, &Others::default())
}

/// [`plan`], where the mailboxes of `others` are each an ordinary folder, never a standard one.
/// A view ([`is_view`]) is left out, unless it is the account's own and an ordinary folder here
/// follows it already (`tied`, #2854): it stays an ordinary folder.
pub(crate) fn plan_for<'a>(mailboxes: &'a [Mailbox], tied: &[(&str, FolderKind)], others: &Others) -> Vec<(&'a Mailbox, FolderKind)> {
    // Looked up by name, the first tie of a name being the one: thousands of mailboxes each
    // searching thousands of ties would be millions of comparisons (#991).
    let mut ties: HashMap<&str, FolderKind> = HashMap::with_capacity(tied.len());
    for (remote, kind) in tied {
        ties.entry(*remote).or_insert(*kind);
    }
    let followed = |m: &Mailbox| !others.has(m) && ties.get(remote_name(m).as_str()) == Some(&FolderKind::Custom);
    let mut plan: Vec<(&Mailbox, FolderKind)> =
        mailboxes.iter().filter(|m| selectable(m) && (!is_view(m) || followed(m))).map(|m| (m, FolderKind::Custom)).collect();
    let mut taken: Vec<FolderKind> = vec![FolderKind::Custom, FolderKind::Outbox];
    let mut give = |guess: &dyn Fn(&Mailbox) -> Option<FolderKind>| {
        for (mailbox, kind) in &mut plan {
            if *kind == FolderKind::Custom
                && !others.has(mailbox)
                && !is_view(mailbox)
                && let Some(found) = guess(mailbox)
                && !taken.contains(&found)
            {
                *kind = found;
                taken.push(found);
            }
        }
    };
    give(&|m| is_inbox(m).then_some(FolderKind::Inbox));
    give(&|m| ties.get(remote_name(m).as_str()).copied());
    give(&kind_from_flags);
    give(&kind_from_name);
    // The Inbox first, then the other standard folders, then the rest, each group in the server's order.
    plan.sort_by_key(|(_, kind)| match kind {
        FolderKind::Inbox => 0,
        FolderKind::Custom => 2,
        _ => 1,
    });
    plan
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod kinds_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn mailbox(name: &str, flags: &[&str]) -> Mailbox {
        Mailbox { name: name.into(), raw: name.into(), delimiter: Some('/'), flags: flags.iter().map(|f| f.to_string()).collect() }
    }

    fn kinds(mailboxes: &[Mailbox]) -> Vec<(String, FolderKind)> {
        kinds_with(mailboxes, &[])
    }

    fn kinds_with(mailboxes: &[Mailbox], tied: &[(&str, FolderKind)]) -> Vec<(String, FolderKind)> {
        plan(mailboxes, tied).into_iter().map(|(m, k)| (m.name.clone(), k)).collect()
    }

    fn one(name: &str, flags: &[&str]) -> FolderKind {
        kinds(&[mailbox(name, flags)]).first().map_or(FolderKind::Outbox, |(_, k)| *k)
    }

    #[test]
    fn flags_say_what_a_mailbox_is_for() {
        assert_eq!(one("Gesendet", &["\\HasNoChildren", "\\Sent"]), FolderKind::Sent);
        assert_eq!(one("Entwürfe", &["\\drafts"]), FolderKind::Drafts);
        assert_eq!(one("Papierkorb", &["\\Trash"]), FolderKind::Deleted);
        assert_eq!(one("Werbung", &["\\JUNK"]), FolderKind::Junk);
        assert_eq!(one("Ablage", &["\\Archive"]), FolderKind::Archive);
        assert_eq!(one("Projects", &["\\HasChildren"]), FolderKind::Custom);
    }

    #[test]
    fn well_known_names_say_it_too() {
        for (name, kind) in [
            ("INBOX", FolderKind::Inbox),
            ("inbox", FolderKind::Inbox),
            ("Sent", FolderKind::Sent),
            ("Sent Items", FolderKind::Sent),
            ("Sent Messages", FolderKind::Sent),
            ("INBOX/Sent", FolderKind::Sent),
            ("Drafts", FolderKind::Drafts),
            ("Trash", FolderKind::Deleted),
            ("Deleted Items", FolderKind::Deleted),
            ("Deleted Messages", FolderKind::Deleted),
            ("Junk", FolderKind::Junk),
            ("SPAM", FolderKind::Junk),
            ("Junk Email", FolderKind::Junk),
            ("Archive", FolderKind::Archive),
            ("Sent/2024", FolderKind::Custom),
            ("Projects/Sent", FolderKind::Custom),
            ("Sentinel", FolderKind::Custom),
            ("Outbox", FolderKind::Custom),
            ("", FolderKind::Custom),
        ] {
            assert_eq!(one(name, &[]), kind, "{name}");
        }
        // A server that separates with dots.
        let dotted = Mailbox { name: "INBOX.Trash".into(), raw: "INBOX.Trash".into(), delimiter: Some('.'), flags: Vec::new() };
        assert_eq!(plan(&[dotted], &[])[0].1, FolderKind::Deleted);
    }

    #[test]
    fn a_folder_keeps_the_job_it_already_has() {
        let list = [mailbox("Sent Items", &[]), mailbox("Sent", &[]), mailbox("Verzonden", &["\\Sent"]), mailbox("Spam", &[]), mailbox("inbox", &[])];
        // With nothing tied yet, the flag decides.
        assert_eq!(kinds(&list)[1], ("Verzonden".to_string(), FolderKind::Sent));
        // The local Sent folder is tied to "Sent": it stays the Sent folder, whatever else turns up.
        let tied = [
            ("Sent", FolderKind::Sent),
            ("Spam", FolderKind::Custom),
            ("Gone", FolderKind::Junk),
            ("Verzonden", FolderKind::Inbox),
            ("INBOX", FolderKind::Inbox),
        ];
        assert_eq!(
            kinds_with(&list, &tied),
            [
                ("inbox".to_string(), FolderKind::Inbox),
                ("Sent".to_string(), FolderKind::Sent),
                // A tie as an ordinary folder says nothing; the name still does.
                ("Spam".to_string(), FolderKind::Junk),
                ("Sent Items".to_string(), FolderKind::Custom),
                ("Verzonden".to_string(), FolderKind::Custom),
            ]
        );
        assert_eq!(remote_name(&list[4]), "INBOX");
        assert_eq!(remote_name(&list[0]), "Sent Items");
    }

    #[test]
    fn unusable_mailboxes_and_views_are_left_out() {
        let list = [
            mailbox("[Gmail]", &["\\Noselect", "\\HasChildren"]),
            mailbox("[Gmail]/All Mail", &["\\All"]),
            mailbox("[Gmail]/Starred", &["\\Flagged"]),
            mailbox("[Gmail]/Important", &["\\Important"]),
            mailbox("Gone", &["\\NonExistent"]),
            mailbox("[Gmail]/Sent Mail", &["\\Sent"]),
        ];
        assert_eq!(kinds(&list), [("[Gmail]/Sent Mail".to_string(), FolderKind::Sent)]);
    }

    #[test]
    fn each_kind_is_given_once_and_the_inbox_comes_first() {
        let list = [
            mailbox("Sent", &[]),
            mailbox("Notes", &[]),
            mailbox("Sent Items", &[]),
            mailbox("Verzonden", &["\\Sent"]),
            mailbox("Trash", &[]),
            mailbox("INBOX", &[]),
            mailbox("Inbox", &[]),
        ];
        assert_eq!(
            kinds(&list),
            [
                ("INBOX".to_string(), FolderKind::Inbox),
                // The flag beats the names, whatever the order.
                ("Verzonden".to_string(), FolderKind::Sent),
                ("Trash".to_string(), FolderKind::Deleted),
                ("Sent".to_string(), FolderKind::Custom),
                ("Notes".to_string(), FolderKind::Custom),
                ("Sent Items".to_string(), FolderKind::Custom),
                ("Inbox".to_string(), FolderKind::Custom),
            ]
        );
    }

    proptest::proptest! {
        #[test]
        fn any_listing_gives_each_standard_kind_once(list in proptest::collection::vec(("[a-zA-Z /.]{0,12}", proptest::collection::vec("\\\\(Sent|Trash|Junk|All|Noselect|Drafts|Archive|x)", 0..3)), 0..12)) {
            let list: Vec<Mailbox> = list.iter().map(|(name, flags)| Mailbox { name: name.clone(), raw: name.clone(), delimiter: Some('/'), flags: flags.clone() }).collect();
            let tied = [("Sent", FolderKind::Sent), ("a", FolderKind::Junk), ("", FolderKind::Deleted), ("b", FolderKind::Outbox)];
            let plan = plan(&list, if list.len().is_multiple_of(2) { &tied[..] } else { &[][..] });
            for kind in FolderKind::STANDARD {
                proptest::prop_assert!(plan.iter().filter(|(_, k)| *k == kind).count() <= 1);
            }
            proptest::prop_assert!(plan.len() <= list.len());
        }
    }
}
