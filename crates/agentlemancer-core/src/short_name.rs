//! A worktree's short name (`ADR-0035`): the folder name less the prefix a project's worktree
//! folders share, `main` for the main checkout. One definition for the list's rows (`reconcile`)
//! and for the tab title `gentle summon` gives a new tab at a worktree (`ADR-0042`).

use std::path::Path;

use crate::reconcile::crypt_title;

/// The prefix a project's worktree folders share (`ADR-0035`): the common
/// prefix, compared as `char`s, of every worktree folder's title and of the main checkout's title
/// counted as `<name>-`, cut after its last ASCII `-` (always a character boundary). Empty when
/// they share no `-`-ended prefix.
///
/// `main_checkout` is `None` for a bare hub (its root is no main checkout); `worktrees` are the
/// listed, non-bare, non-root entries no hide glob matches.
#[must_use]
pub fn worktree_prefix<'a>(
    main_checkout: Option<&Path>,
    worktrees: impl IntoIterator<Item = &'a Path>,
    home: Option<&Path>,
) -> String {
    let main = main_checkout.map(|root| format!("{}-", crypt_title(root, home)));
    let mut names = main.into_iter().chain(
        worktrees
            .into_iter()
            .map(|worktree| crypt_title(worktree, home)),
    );
    let Some(mut common) = names.next() else {
        return String::new();
    };
    for name in names {
        let shared: usize = common
            .chars()
            .zip(name.chars())
            .take_while(|(left, right)| left == right)
            .map(|(left, _)| left.len_utf8())
            .sum();
        common.truncate(shared);
    }
    match common.rfind('-') {
        Some(dash) => {
            common.truncate(dash + 1);
            common
        }
        None => String::new(),
    }
}

/// `main` for the main checkout; else `title` with the project's `prefix` removed when it starts
/// with it and something remains; else `title` whole.
#[must_use]
pub fn short_name(title: &str, main: bool, prefix: &str) -> String {
    if main {
        return "main".to_owned();
    }
    match title.strip_prefix(prefix) {
        Some(rest) if !rest.is_empty() => rest.to_owned(),
        Some(_) | None => title.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{short_name, worktree_prefix};
    use std::path::Path;

    #[test]
    fn the_prefix_is_the_shared_dash_ended_start_of_the_main_checkout_and_its_worktrees() {
        let worktrees = [Path::new("/s/proj-alpha"), Path::new("/s/proj-beta")];
        let prefix = worktree_prefix(Some(Path::new("/s/proj")), worktrees, None);
        assert_eq!(prefix, "proj-");
        assert_eq!(short_name("proj-alpha", false, &prefix), "alpha");
        assert_eq!(short_name("proj", true, &prefix), "main");
        assert_eq!(
            short_name("proj-", false, &prefix),
            "proj-",
            "nothing would remain"
        );
        assert_eq!(short_name("other", false, &prefix), "other");
    }

    #[test]
    fn a_bare_hub_has_no_main_checkout_and_no_names_share_nothing() {
        assert_eq!(worktree_prefix(None, [], None), "");
        assert_eq!(
            worktree_prefix(None, [Path::new("/h/a-x"), Path::new("/h/a-y")], None),
            "a-"
        );
        assert_eq!(
            worktree_prefix(Some(Path::new("/s/p")), [Path::new("/s/q")], None),
            ""
        );
    }
}
