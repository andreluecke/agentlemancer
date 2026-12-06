//! Where a Summon's new pane goes — its **Landing** (`ADR-0042`, ruling L7): with its worktree.
//! No place there → a new tab at the folder; one place → a split beside it, in its tab; two or
//! more → the preferred place when it is one of them, else the first in (window, tab, pane)
//! order. Pure: the shell lists the panes and names the preferred one.

use std::path::{Path, PathBuf};

use crate::domain::{InertText, PaneId, TabId, WindowId};
use crate::ports::{PaneObservation, SHADOWREALM_WORKSPACE};

/// A pane as the landing rule needs it, from one `list_panes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingPane {
    /// The pane.
    pub pane: PaneId,
    /// Its window.
    pub window: WindowId,
    /// Its tab.
    pub tab: TabId,
    /// Its working directory, when the mux reported one.
    pub cwd: Option<PathBuf>,
    /// Its window is in the Shadowrealm.
    pub parked: bool,
}

impl LandingPane {
    /// The landing facts of one observed pane; `parked` when its workspace is the Shadowrealm.
    #[must_use]
    pub fn observed(pane: &PaneObservation) -> Self {
        Self {
            pane: pane.pane,
            window: pane.window,
            tab: pane.tab,
            cwd: pane.cwd.clone(),
            parked: pane.workspace == SHADOWREALM_WORKSPACE,
        }
    }
}

/// Whose places these are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceScope {
    /// A worktree among every worktree its repository lists: a pane is a place when this worktree
    /// is its cwd's longest prefix among them (as `reconcile`'s places).
    Worktree {
        /// The worktree.
        toplevel: PathBuf,
        /// Every non-bare worktree its repository lists, `toplevel` included.
        listed: Vec<PathBuf>,
    },
    /// A folder that is no worktree: a pane is a place when its cwd lies inside it.
    Folder(PathBuf),
}

/// The worktree of `listed` whose path is the longest prefix of `cwd` (component-wise).
pub(crate) fn longest_prefix<'a>(listed: &'a [PathBuf], cwd: &Path) -> Option<&'a PathBuf> {
    listed
        .iter()
        .filter(|path| !path.as_os_str().is_empty() && cwd.starts_with(path))
        .max_by_key(|path| path.components().count())
}

/// The scope's places, in (window, tab, pane) order; a pane without a cwd is none.
#[must_use]
pub fn places(scope: &PlaceScope, panes: &[LandingPane]) -> Vec<LandingPane> {
    let mut places: Vec<LandingPane> = panes
        .iter()
        .filter(|pane| {
            pane.cwd.as_deref().is_some_and(|cwd| match scope {
                PlaceScope::Worktree { toplevel, listed } => {
                    longest_prefix(listed, cwd) == Some(toplevel)
                }
                PlaceScope::Folder(folder) => cwd.starts_with(folder),
            })
        })
        .cloned()
        .collect();
    places.sort_by_key(|place| (place.window, place.tab, place.pane));
    places
}

/// Where a Summon lands (L7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// A new tab at the folder (no place, or `--tab`).
    NewTab,
    /// A split beside this place, in its tab.
    Beside {
        /// The place.
        pane: PaneId,
        /// Why this one.
        chosen: Chosen,
    },
}

/// Why this place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    /// It is the one place.
    OnlyPlace,
    /// It is the preferred pane, one of `places`.
    Preferred {
        /// How many places there were.
        places: usize,
    },
    /// No preferred pane among the `places`: the first in (window, tab, pane) order.
    FirstInTabOrder {
        /// How many places there were.
        places: usize,
    },
}

/// L7: parked places are skipped (a split beside one would land in the Shadowrealm, out of
/// sight); none left or `force_tab` → [`Landing::NewTab`]; one → beside it; two or more → the
/// `preferred` pane when it is one of them, else the first in (window, tab, pane) order.
/// `places` is [`places`]' answer.
#[must_use]
pub fn summon_landing(
    places: &[LandingPane],
    preferred: Option<PaneId>,
    force_tab: bool,
) -> Landing {
    if force_tab {
        return Landing::NewTab;
    }
    let visible: Vec<&LandingPane> = places.iter().filter(|place| !place.parked).collect();
    match visible.as_slice() {
        [] => Landing::NewTab,
        [only] => Landing::Beside {
            pane: only.pane,
            chosen: Chosen::OnlyPlace,
        },
        [first, ..] => {
            let count = visible.len();
            match preferred.filter(|pane| visible.iter().any(|place| place.pane == *pane)) {
                Some(pane) => Landing::Beside {
                    pane,
                    chosen: Chosen::Preferred { places: count },
                },
                None => Landing::Beside {
                    pane: first.pane,
                    chosen: Chosen::FirstInTabOrder { places: count },
                },
            }
        }
    }
}

/// `ψ <short>`, the short name minted inert.
#[must_use]
pub fn worktree_tab_title(short: &str) -> InertText {
    InertText::from_untrusted(&format!("ψ {short}"))
}

#[cfg(test)]
mod tests {
    use super::{
        Chosen, Landing, LandingPane, PlaceScope, places, summon_landing, worktree_tab_title,
    };
    use crate::domain::{PaneId, TabId, WindowId};
    use std::path::PathBuf;

    fn pane(id: u64, window: u64, tab: u64, cwd: Option<&str>) -> LandingPane {
        LandingPane {
            pane: PaneId::new(id),
            window: WindowId::new(window),
            tab: TabId::new(tab),
            cwd: cwd.map(PathBuf::from),
            parked: false,
        }
    }

    fn ids(found: &[LandingPane]) -> Vec<u64> {
        found.iter().map(|place| place.pane.as_u64()).collect()
    }

    fn worktree(toplevel: &str, listed: &[&str]) -> PlaceScope {
        PlaceScope::Worktree {
            toplevel: PathBuf::from(toplevel),
            listed: listed.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn a_worktree_owns_the_panes_whose_longest_listed_prefix_it_is_in_tab_order() {
        let panes = [
            pane(9, 1, 3, Some("/r/src")),
            pane(2, 0, 5, Some("/r")),
            pane(3, 0, 1, Some("/r-x")),
            pane(4, 0, 1, Some("/r/nested/deep")),
            pane(5, 0, 0, None),
            pane(1, 0, 1, Some("/r")),
        ];
        let scope = worktree("/r", &["/r", "/r-x", "/r/nested"]);
        assert_eq!(ids(&places(&scope, &panes)), [1, 2, 9]);
        let nested = worktree("/r/nested", &["/r", "/r-x", "/r/nested"]);
        assert_eq!(ids(&places(&nested, &panes)), [4]);
    }

    #[test]
    fn a_folder_owns_the_panes_inside_it() {
        let panes = [
            pane(1, 0, 0, Some("/notes/a")),
            pane(2, 0, 0, Some("/notesx")),
            pane(3, 0, 0, Some("/notes")),
            pane(4, 0, 0, None),
        ];
        let found = places(&PlaceScope::Folder(PathBuf::from("/notes")), &panes);
        assert_eq!(ids(&found), [1, 3]);
    }

    #[test]
    fn no_place_or_a_forced_tab_is_a_new_tab_and_one_place_is_beside_it() {
        assert_eq!(summon_landing(&[], None, false), Landing::NewTab);
        let one = [pane(4, 0, 0, Some("/r"))];
        assert_eq!(
            summon_landing(&one, None, false),
            Landing::Beside {
                pane: PaneId::new(4),
                chosen: Chosen::OnlyPlace
            }
        );
        assert_eq!(summon_landing(&one, None, true), Landing::NewTab);
    }

    #[test]
    fn parked_places_are_skipped() {
        let mut parked = pane(4, 0, 0, Some("/r"));
        parked.parked = true;
        assert_eq!(
            summon_landing(&[parked.clone()], None, false),
            Landing::NewTab
        );
        let both = [parked, pane(7, 1, 0, Some("/r"))];
        assert_eq!(
            summon_landing(&both, Some(PaneId::new(4)), false),
            Landing::Beside {
                pane: PaneId::new(7),
                chosen: Chosen::OnlyPlace
            }
        );
    }

    #[test]
    fn an_observed_pane_in_the_shadowrealm_is_never_a_landing() {
        // L7 from the observation itself, not a hand-set `parked`: the worktree's only place
        // sits in the Shadowrealm workspace, so the summon gets a new tab.
        let observation = |id: u64, workspace: &str| crate::ports::PaneObservation {
            pane: PaneId::new(id),
            tab: TabId::new(id),
            window: WindowId::new(id),
            workspace: workspace.to_owned(),
            cwd: Some(PathBuf::from("/r")),
            tty: None,
            tab_title: None,
            is_active: true,
            is_zoomed: false,
            pane_title: None,
        };
        let observed = [LandingPane::observed(&observation(
            4,
            crate::ports::SHADOWREALM_WORKSPACE,
        ))];
        let scope = worktree("/r", &["/r"]);
        assert_eq!(
            summon_landing(&places(&scope, &observed), None, false),
            Landing::NewTab
        );
        let visible = [LandingPane::observed(&observation(4, "default"))];
        assert_eq!(
            summon_landing(&places(&scope, &visible), None, false),
            Landing::Beside {
                pane: PaneId::new(4),
                chosen: Chosen::OnlyPlace
            }
        );
    }

    #[test]
    fn several_places_prefer_the_preferred_else_the_first_in_order() {
        let several = [pane(2, 0, 0, Some("/r")), pane(8, 0, 1, Some("/r"))];
        assert_eq!(
            summon_landing(&several, Some(PaneId::new(8)), false),
            Landing::Beside {
                pane: PaneId::new(8),
                chosen: Chosen::Preferred { places: 2 }
            }
        );
        for preferred in [None, Some(PaneId::new(99))] {
            assert_eq!(
                summon_landing(&several, preferred, false),
                Landing::Beside {
                    pane: PaneId::new(2),
                    chosen: Chosen::FirstInTabOrder { places: 2 }
                }
            );
        }
        assert_eq!(
            summon_landing(&several, Some(PaneId::new(8)), true),
            Landing::NewTab
        );
    }

    #[test]
    fn the_tab_title_is_psi_and_the_short_name_inert() {
        assert_eq!(worktree_tab_title("alpha").as_str(), "ψ alpha");
        assert_eq!(worktree_tab_title("a\u{1b}[2J").as_str(), "ψ a<U+001B>[2J");
    }
}
