Feature: Worktrees: projects and worktrees observed from git, read-only git facts, go to worktree
  agentlemancer draws every worktree of every known project, says where its work stands without ever
  writing to the repository, and takes the user there (ADR-0031, ADR-0032). One scenario per
  acceptance item, each naming its oracle.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, PI_CODING_AGENT_DIR and data dir
    And every git fixture child runs with a cleared environment bound to the fixture (git_fixture.rs)

  Scenario: the list (J23)
    Given a repository added with `gentle project add`, three linked worktrees, one glob-hidden
    And the worktrees' names sort against their creation order, each created in a later millisecond than the last, and every linked path sorts before the main checkout's
    Then every worktree row is drawn, the main checkout first, then newest first
    And the glob-hidden worktree appears marked `hidden` while an agent lives in it
    And it stays, without a Card, after that agent is Buried, and leaves when the agent ends
    And every agent's Card is a row under its own worktree, and a Waiting or Done one is also listed in Needs you and a Busy one in Working (ADR-0035, ADR-0037)
    And Needs you (Waiting, then Done) and Working are drawn above every project
    And within each state the oldest change comes first: two Waiting and two Busy Cards, each changed against its tree, title, session and first-appearance order, each change seen before the next
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test worktree_list_journey -- --ignored`

  Scenario: go to worktree (J24)
    Given worktrees with no place, one place, two places and one parked place
    Then enter on the first opens a new tab whose pane reports the worktree's folder as its cwd: a new pane, in none of the tabs that existed before, the parked workspace's included
    And enter on the second activates its one pane
    And enter on the third opens the picker in tab order, and choosing the second place activates it
    And enter on the fourth Calls the parked pane next to the sidebar, out of the Shadowrealm
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test go_to_worktree_journey -- --ignored`

  Scenario: facts (J25)
    Given ADR-0032's fixture estate added as a project
    Then the worktree row (its cells, `✎`, ↑↓ and lines — ADR-0035; the merged-against-base words are the overlay's alone) and the info overlay show, per branch:
      | branch    | row                 | overlay                                                  |
      | empty     | □ □ □               | merged: empty: no work of its own                        |
      | squashed  | □ □ □  +1 −0        | merged: merged (squash: 1 files landed); local only      |
      | partly    | □ □ □  +2 −0        | merged: partly landed: 1 of 2 files; lines: +2 −0        |
      | unmerged  | □ □ □  +1 −0        | merged: not merged; lines: +1 −0                         |
      | dirty     | ✎                   | changed: 1; untracked: 2                                 |
      | tracker   | □ □ □, no ↑/↓       | location: local only, tracks refs/remotes/origin/main    |
      | pushed    | ⬓ □ □  ↑1, no ↓     | location: pushed to origin ahead 1, behind 0             |
      | published | ⬓ □ □  ↑1           |                                                          |
      | diverged  | ⬓ □ □  ↑1 ↓1        | location: pushed to origin ahead 1, behind 1             |
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test worktree_facts_journey -- --ignored`

  Scenario: projects (J26)
    Then `gentle project hide` and `gentle project unhide` say what they did, and the sidebar and state.json follow
    And `h` on a project header hides it
    And `ctrl-u` on its Finder row unhides it
    And an added-then-hidden repository and plain folder that never held a Session are listed in the Finder and unhidden there
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test projects_journey -- --ignored`

  Scenario: the prime directive (hermetic)
    Given ADR-0032's fixture estate, plus a never-checked-out worktree of its partial clone
    And an installation whose system git config sends Trace2 events outside the estate and gives a tracked file a marker-writing clean filter
    When the gather observes it 32 times, a tick apart, the fact lane planning every drawn row
    Then every byte, mode and mtime under the estate is unchanged, the index included, with no filter marker and no new pack
    And every probe call carried GIT_CONFIG_NOSYSTEM=1, and the hostile system config was never read
    And the gathers' own `status` without `GIT_CONFIG_NOSYSTEM` runs the hostile filter in a throwaway copy
    And the gathers' own `status` without `--no-optional-locks` rewrites the index in a throwaway copy
    And the gathers' own lines `diff` without `GIT_NO_LAZY_FETCH` fetches a pack in a throwaway copy
    And the resolver's environment without `GIT_CONFIG_NOSYSTEM` writes the hostile Trace2 file
    And the oracle is green — Oracle: `cargo test -p agentlemancer --lib worktree_acceptance_tests::many_gathers_over_the_estate_change_no_byte_and_each_guard_is_load_bearing`
    And the same claims at the probe are green — Oracle: `cargo test -p agentlemancer-e2e --test worktree_facts`

  Scenario: old state (hermetic)
    Given two state.json files written by the store with different permutations of group_order and card_order
    When both are loaded over the same observations
    Then the derived list and the sidebar's rows are identical, in the observations' own order
    And saving each back leaves both fields exactly as that file held them
    And the oracle is green — Oracle: `cargo test -p agentlemancer --lib worktree_acceptance_tests::two_old_state_files_with_permuted_orders_render_one_list_and_save_both_fields_unchanged`
