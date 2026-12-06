Feature: Worktree lifecycle: create a worktree and land an agent there, from the CLI and the cockpit, remove it, and sweep
  `gentle worktree add <name> [--new] [--from <ref>]` creates a worktree for a branch, through git
  with the repository's own hooks, at the folder `[worktrees] path` names; `gentle summon <harness>
  <folder> [--tab]` starts an agent there, landing with the worktree (ADR-0042). The later sections
  cover removing a worktree and its merged branch (ADR-0043), the cockpit's `n` and `s` (ADR-0044),
  and sweep and the Spell's input (ADR-0045). Each scenario names its oracle.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, data dir and config dir
    And every `gentle` child of the CLI tests sees a PATH holding only a recording git, and hostile GIT_DIR, GIT_WORK_TREE, GIT_INDEX_FILE and GIT_COMMON_DIR that must redirect nothing
    And every e2e journey runs in a private headless WezTerm with a cleared environment

  Scenario: A1 — an existing local branch is checked out at the default path
    Given a repository at <root>/repo with a local branch b
    When `gentle worktree add b` runs in it
    Then git creates <root>/repo-b on b, and stdout is that path alone
    And stderr says "checked out the existing branch"
    And no branch is created
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a1_an_existing_local_branch_is_checked_out_at_the_default_path_and_only_the_path_is_stdout`)

  Scenario: A2 — a remote-tracking branch from the last fetch becomes a local branch tracking it
    Given a second repository fetched once as origin, holding b, and origin's URL then pointing nowhere
    When `gentle worktree add b` runs
    Then local b exists at origin/b's commit with origin/b as its upstream, checked out in <root>/repo-b
    And stderr says "tracking origin/b"
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a2_a_remote_tracking_branch_becomes_a_local_branch_tracking_it`)

  Scenario: A3 — a new name branches from the project's base
    Given no branch b anywhere, and the main checkout on topic, one commit past main
    When `gentle worktree add b` runs
    Then b is created at main's tip (never at the invoking HEAD) with no upstream, and stderr says "from the base main" and main's short tip
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a3_a_new_name_branches_from_the_project_base_and_says_which`)

  Scenario: A4 — --new refuses an existing branch
    Given a local branch b and a remote-tracking branch origin/c
    When `gentle worktree add b --new` and `gentle worktree add c --new` run
    Then each exits 1 saying the branch "already exists", and no folder and no branch is created
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a4_new_refuses_an_existing_local_or_remote_tracking_branch_and_writes_nothing`)

  Scenario: A5 — --from starts the new branch at a ref; an invalid ref writes nothing
    When `gentle worktree add b --from HEAD~1` runs
    Then b is at main~1's commit and stderr says "from HEAD~1"
    When `gentle worktree add c --from no-such-ref` runs
    Then it exits 1 saying the ref "does not name a commit", and nothing is created
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a5_from_starts_the_new_branch_at_the_ref_and_an_invalid_ref_writes_nothing`)

  Scenario: A6 — the template places and slugs; an invalid template and a bad slug refuse
    Given `[worktrees] path = "~/wt/{repo}/{slug}"` and HOME the test's temp home
    When `gentle worktree add fix/1234` runs
    Then the worktree is ~/wt/repo/fix-1234 on fix/1234
    Given `[worktrees] path = "{parent}/{repo}-wt"`
    Then `gentle worktree add b` and `gentle project add` each exit 1 naming `[worktrees] path` and `{slug}`, and nothing is created
    And names whose slug is empty (`+`) or that could leave the folder (`..`, `../x`, `a/../../x`) and the empty name exit 1 and create nothing
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a6_the_template_places_and_slugs_the_worktree_under_home`, `a6_a_template_without_slug_refuses_every_command_that_loads_the_config`, `a6_an_empty_or_escaping_slug_and_an_empty_name_refuse_and_write_nothing`)

  Scenario: A7 — an existing target path refuses before any write
    Given an empty folder at <root>/repo-b and a file at <root>/repo-c
    When `gentle worktree add b` and `gentle worktree add c` run
    Then each exits 1 saying it "already exists", no branch is created, the folder stays empty and git worktree add never ran
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a7_an_existing_target_path_refuses_before_any_write_even_an_empty_folder`)

  Scenario: A8 — outside a repository, a plain folder, a bare hub; the same project from a linked worktree
    When `gentle worktree add b` runs in a folder outside every repository, in a plain folder and in a bare hub
    Then each exits 1 naming why ("not in a git repository", "bare") and nothing is created
    When it runs in a linked worktree <root>/repo-fix whose branch fix is one commit past main, or a subfolder of the main checkout
    Then the new worktree is <root>/repo-b (the main checkout's sibling), and b starts at main's tip, never at fix's HEAD
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a8_outside_a_repository_a_plain_folder_and_a_bare_hub_are_refused`, `a8_a_linked_worktree_and_a_subfolder_name_the_same_project`)

  Scenario: A9 — the repository's post-checkout hook runs; a failing one is reported
    Given a post-checkout hook that writes its arguments to a marker in its working folder
    When `gentle worktree add b` runs
    Then the marker is in the new worktree, holding the null ref and 1
    Given a post-checkout hook that prints "hook says no" and exits 7
    When `gentle worktree add b` runs
    Then it exits 1, stderr holds "hook says no" and "status 7" and never a success line, and stdout is the path of the worktree git created
    Given a git that refuses `git worktree add` without creating anything and then cannot read the branches
    When `gentle worktree add c` runs
    Then it exits 1, stdout is empty, stderr says whether the branch "c" exists is unknown, holds git's own words, and says neither "is kept" nor "nothing else was created"
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a9_the_repositorys_post_checkout_hook_runs_in_the_new_worktree`, `a9_a_failing_hook_is_reported_with_its_stderr_and_never_as_a_clean_success`, `a9_a_refused_write_whose_branch_reread_fails_claims_nothing_about_the_branch`)

  Scenario: A10 — nothing is fetched
    Given origin's URL points nowhere and a second remote whose upload-pack writes a marker
    When A1's and A3's commands run
    Then both succeed, the marker is absent, and no git call fetches, pulls, pushes, lists a remote or names `remote`
    And the only write is one `git worktree add` with no `-f`, `--force`, `-B`, `--detach` or `--no-checkout`, a refusal runs none, and no branch is deleted or merged
    Given a git that reports version 2.43.0
    When `gentle worktree add b` runs
    Then it exits 1 naming git 2.43 and 2.44, runs no `git worktree add`, and creates no folder and no branch
    And with a git that reports 2.44.0 the same command creates the worktree
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a10_nothing_is_fetched_even_with_an_unreachable_remote_and_a_spied_one`, `the_only_write_is_one_worktree_add_never_forced_and_a_refusal_runs_none`, `a10_a_git_older_than_2_44_refuses_before_any_write_naming_its_version`)

  Scenario: A11 — gentle summon refuses outside WezTerm, and writes nothing to the data dir
    Given the data dir does not exist
    When `gentle summon claude <folder>` runs with no $WEZTERM_PANE, and again with a pane but no reachable mux
    Then each exits 1 and says "nothing was started", the first naming $WEZTERM_PANE
    When a stand-in `wezterm` lists one pane outside the folder and refuses every other call
    Then `gentle summon claude <folder>` exits 1 saying "WezTerm did not start the pane" and "nothing was started"
    And the data dir still does not exist
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a11_summon_outside_wezterm_refuses_and_exits_non_zero`, `summon_writes_nothing_to_the_data_dir_even_when_the_spawn_is_refused`)

  Scenario: A12 — gentle summon lands with the worktree (J41)
    Given a private headless WezTerm, a stand-in harness configured as `[programs] claude`, and a repository proj with a linked worktree proj-beta
    When `gentle worktree add alpha` runs and its stdout is given to `gentle summon claude`
    Then with no place a new tab opens at proj-alpha, titled "ψ alpha", running the stand-in, its pane active
    And with one place in proj-beta the agent splits beside it in its tab, the new pane active and the place not
    And `--tab` opens a new tab titled "ψ beta"
    And `--tab` into the main checkout proj opens a new tab titled "ψ main"
    And with several places it lands beside the pane it ran in when that is one, else beside the first place in (window, tab, pane) order
    And no summon adds an entry to the data dir
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test summon_journey -- --ignored` (`j41_ag_summon_lands_in_a_titled_new_tab_beside_its_place_or_where_forced`)

  Scenario: A13 — an unknown harness word and a missing folder refuse by name
    When `gentle summon nope <folder>` runs
    Then it exits 2 with `no such Harness: "nope"` listing `claude`, `opencode` and `omp`
    When `gentle summon claude <missing>` runs
    Then it exits 1 saying the folder "does not exist" and "nothing was started"
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a13_an_unknown_harness_and_a_missing_folder_refuse_naming_the_reason`)

  Scenario: A14 — every new output line passes the inert boundary
    When a branch name, a repository folder name, a hook's output and a summon folder carry an escape byte
    Then no raw ESC reaches stdout or stderr, and each shows as <U+001B>
    And `gentle --help` lists both verbs' grammar
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_cli.rs` (`a14_foreign_text_reaches_the_terminal_inert`, `help_names_both_verbs`)

  Scenario: A15 — the battery and the journey are green, and the documents are true
    Then tests, clippy with zero warnings, rustfmt and rustdoc all pass, J41 passes, and AGENTS.md, README.md, CONTEXT.md and docs/ARCHITECTURE.md describe the code after the last change
    And the oracle is green — Oracle: `scripts/battery-test.sh`, `cargo test -p agentlemancer-e2e --test summon_journey -- --ignored`

  # ---- Remove a worktree (`d`, `gentle worktree remove`) and its branch when proven merged
  # (ADR-0043). Every `gentle worktree remove` child of the hermetic tests sees no `wezterm` and no
  # `ps`, so the headless tick reads both as unreadable.

  Scenario: S2-A1 — a clean linked worktree is removed and its branch kept
    Given a repository with a clean linked worktree on branch feat
    When `gentle worktree remove <worktree>` runs
    Then it exits 0, the folder is gone and git no longer lists it
    And branch feat still exists, and stderr says "removed the worktree" and "branch feat is kept"
    And stdout is empty, no `-f` was passed, and the data dir was not created
    Given instead feat pushed with an upstream to a github.com remote, and a recording stand-in gh that would report its PR merged at feat's tip
    Then the same command removes the worktree, keeps feat unmoved, says "branch feat is kept", and no gh process starts
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a1_a_clean_linked_worktree_is_removed_and_its_branch_kept`, `s2_a1_keeping_the_branch_starts_no_gh_even_with_a_github_upstream`)

  Scenario: S2-A2 — a proven-merged branch is deleted with --delete-branch; an unmerged one refuses
    Given feat squash-merged into main (every change it introduces landed on main)
    When `gentle worktree remove <worktree> --delete-branch` runs
    Then the worktree and the local branch feat are gone, and stderr says "deleted branch feat" and "merged: landed on main"
    And git was asked `worktree remove` before `branch -D -- feat`, and never `branch -d`, `-f`, `push` or `fetch`
    Given feat merged into main with --no-ff instead
    Then the same command deletes it saying "merged: in main"
    Given a proven-merged branch named --show-current (a valid ref git lists for the worktree)
    Then the same command deletes it, git having been asked `branch -D -- --show-current`
    Given feat with a commit that never landed
    Then it exits 1 saying "not proven merged" and "nothing was removed", and no `worktree remove` ran
    Given feat with two commits of its own, its newest tree squash-landed on main
    Then `--delete-branch` deletes the worktree and feat saying "merged: landed on main"
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a2_a_squash_landed_branch_is_deleted_with_the_worktree_naming_the_evidence`, `s2_a2_a_true_merge_with_its_own_work_is_proven_in_the_base`, `s2_a2_a_proven_branch_whose_name_begins_with_a_dash_is_deleted_not_read_as_an_option`, `s2_a2_an_unmerged_branch_refuses_delete_branch_before_any_write`, `s2_a2_a_branch_whose_newest_own_commit_is_its_landed_tip_is_deleted`)

  Scenario: S2-A3 — a branch with no commits of its own is never proven merged
    Given a worktree on fresh, created from main with no commit of its own, main at its tip or moved on
    When `gentle worktree remove <worktree> --delete-branch` runs
    Then it exits 1 saying "it has no commits of its own" and "nothing was removed"
    Given feat squash-merged into main, and a worktree on fresh created at feat's tip with nothing of its own
    Then fresh's changes have all landed on main, yet `--delete-branch` exits 1 saying "it has no commits of its own", and nothing is written
    Given feat with a commit of its own whose creation record is gone from its reflog, and a stand-in gh reporting PR #12 merged at feat's tip
    Then `--delete-branch` exits 1 saying "whether it has commits of its own is unknown", no gh process starts, and nothing is written
    Given feat with two commits of its own, reset back to the older one, and exactly the older tree landed on main
    Then `--delete-branch` exits 1 saying "whether it has commits of its own is unknown" and "nothing was removed"; the folder, feat and main are as they were and no git write ran
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a3_a_branch_with_no_commits_of_its_own_is_never_proven_merged`, `s2_a3_an_untouched_branch_created_from_a_squash_landed_tip_is_never_proven_merged`, `s2_a3_a_merged_pr_proves_nothing_when_own_work_cannot_be_read`, `s2_a3_own_work_reset_out_of_the_tip_is_never_proven_even_when_the_older_commit_landed`)

  Scenario: S2-A4 — gh proves a PR merged only at the branch's own head
    Given feat unmerged locally, pushed with an upstream to a github.com remote, and a stand-in gh
    When gh reports PR #12 merged with its head at feat's tip
    Then `--delete-branch` deletes feat saying "merged: PR #12", after exactly one gh call
    When gh reports PR #12 merged at another head, or closed
    Then it refuses saying "PR #12 was merged at" or "PR #12 is closed", and nothing is removed
    When `[github] pull_requests = false`
    Then no gh process starts and it refuses as not proven merged
    And through the cockpit, with neither branch landed on main: `d` on a worktree whose PR the lane reports merged at its tip reads `[x] also delete branch proven (merged: PR #12)`, and y removes the worktree and deletes the local branch, origin's branch staying; `d` on one whose PR was merged at another head reads `branch elsewhere is kept (not proven merged)`, unboxed, and y keeps the branch at its tip
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a4_gh_merged_at_the_branchs_own_head_proves_it`, `s2_a4_gh_merged_at_another_head_or_closed_refuses`, `s2_a4_pull_requests_off_starts_no_gh`), `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_d_deletes_a_branch_its_pr_merged_at_its_tip_and_keeps_one_merged_at_another_head`)

  Scenario: S2-A5 — every gate refuses and writes nothing; a dirty worktree is git's refusal
    Then the main checkout refuses with "is the main checkout"
    And a detached HEAD with an unreferenced commit refuses with "commit(s) no branch, tag, or remote holds"
    And a gone folder refuses with "is already gone"
    And a folder whose parent cannot be read refuses with "could not read the folder", never "is already gone"
    And a worktree git cannot answer about refuses with "could not tell whether", never "is not a linked worktree's own folder"
    And with a data dir holding only state.json, the main checkout's refusal and a removal that Buries nothing leave the data dir byte-identical, no events folder created
    And a Raised Card in the worktree whose liveness cannot be read refuses with "Slay it first", state.json byte-identical
    And a Buried Session in the worktree whose liveness cannot be read refuses with "Slay it first" and "Buried", state.json byte-identical
    And a live agent in the worktree refuses `d` and the CLI alike with "an agent is still working in it — Slay it first"
    And a live agent whose Card was Buried with b opens no removal offer, and refuses `d` and the CLI alike, the CLI naming it "Buried" and "still running", and it stays Buried
    And a dirty worktree with a proven branch and --delete-branch shows git's own "contains modified or untracked files", keeps the branch, runs no `branch -D`, and says "branch feat is still there at" from a read-back
    And a worktree whose committed .gitignore ignores child/, with a linked worktree at <worktree>/child holding an uncommitted file, refuses — git's status of the parent being clean — saying the child "is inside it" and "nothing was removed", the child's files byte-identical and both worktrees listed
    And `d` on that parent flashes the nested-worktree refusal — its full form "the worktree … is inside it … nothing was removed" where it fits the footer, else the compact "another worktree is inside it" — and opens no dialog, and a Bury of its Dead Card makes no removal offer
    And a never-Raised Session whose recorded folder is a symlink to the worktree refuses `gentle worktree remove` given the real path and the symlink alike, with "Slay it first" and its title
    And with Claude Code's projects folder unreadable, a worktree holding one of its Sessions refuses with "could not read" and "whether an agent is working in it is unknown", never removed as if no agent were there
    And a Raised Session whose recorded folder is empty, or relative, and whose liveness cannot be read refuses with "could not tell whether an agent is working in it" and its title — its place is unknown, never "elsewhere" — the worktree, its branch and state.json untouched
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a5_the_main_checkout_is_refused_and_nothing_is_written`, `s2_a5_a_detached_head_with_unreferenced_commits_is_refused`, `s2_a5_a_gone_folder_is_refused`, `s2_a5_a_folder_that_cannot_be_read_is_refused_as_unread_never_as_gone`, `s2_a5_a_worktree_probe_that_fails_is_refused_as_unread_never_as_not_a_worktree`, `s2_a5_a_refusal_and_a_removal_create_nothing_in_an_existing_data_dir`, `s2_a5_a_raised_card_whose_liveness_cannot_be_read_refuses_like_a_living_agent`, `s2_a5_a_buried_session_whose_liveness_cannot_be_read_refuses_like_a_living_agent`, `s2_a5_a_living_session_whose_folder_is_empty_or_relative_refuses_as_unknown`, `s2_a5_a_dirty_worktree_is_gits_refusal_verbatim_and_nothing_else_happens`, `s2_a5_a_worktree_with_another_worktree_inside_it_is_refused`, `s2_a5_an_agent_whose_folder_is_a_symlink_to_the_worktree_refuses_like_one_in_it`, `s2_a5_an_unreadable_session_catalog_refuses_as_unknown_never_as_empty`), `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_a_living_agent_refuses_d_and_ag_worktree_remove`, `j42_a_buried_running_agent_refuses_d_and_ag_worktree_remove`, `j42_a_worktree_with_another_inside_it_is_refused_by_d_and_makes_no_offer`)

  Scenario: S2-A6 — Dead Raised Cards are Buried by a removal and stay in the Finder
    Given two linked worktrees, each holding one Dead Raised Card
    When `gentle worktree remove` removes the first, and `d` then `y` removes the second
    Then each Card is Buried in state.json, the CLI says "Buried 1 Dead Card", the dialog said "1 Dead Card in it is Buried with it"
    And the Finder lists both
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_dead_cards_are_buried_by_the_cli_and_by_d_and_stay_in_the_finder`)

  Scenario: S2-A7 — the proof is re-checked before the branch write
    Given a proven branch whose tip moves while the dialog is open
    When the user answers y
    Then the worktree is removed, the branch is kept at its new tip, and the notices say "its tip moved from"
    Given `gentle worktree remove --delete-branch`, and the tip moved while git removed the worktree
    Then it exits 1, the worktree is gone, the branch is kept, and stderr says "branch feat is kept: its tip moved from"
    Given `gentle worktree remove --delete-branch` on a squash-landed feat, and main reset back over its squash commit while git removed the worktree, feat's tip unchanged
    Then it exits 1, the worktree is gone, the branch is kept, no `branch -D` ran, and stderr says "branch feat is kept: the base main moved from"
    Given `gentle worktree remove --delete-branch` on a squash-landed feat, and every ref read failing once git removed the worktree
    Then it exits 1, the worktree is gone, no `branch -D` ran, feat is at its tip, and stderr says "agentlemancer did not delete branch feat: its tip could not be re-read" and "whether it is still there is unknown", never "branch feat is kept"
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_a_tip_moved_after_the_dialog_opened_keeps_the_branch_and_says_why`), `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a7_a_tip_moved_during_the_removal_keeps_the_branch_and_says_why`, `s2_a7_a_base_moved_during_the_removal_keeps_the_branch_and_says_why`, `s2_a7_a_branch_whose_tip_cannot_be_re_read_is_not_deleted_and_said_unknown`)

  Scenario: S2-A8 — d on a merged and on an unmerged worktree row (J42)
    Given a project with j42-shipped squash-landed, j42-wip unmerged, and a shell in j42-shipped whose tab is titled "ψ shipped"
    When `d` is pressed on ψ wip
    Then the dialog reads `Delete the worktree "j42-wip"? Yes / No` and `branch wip is kept (not proven merged)`, with no checkbox, and enter closes it doing nothing
    When `d` is pressed on ψ shipped
    Then the dialog reads `[x] also delete branch shipped (merged: landed on main)` and `1 open pane stays: tab ψ shipped`
    And space turns the box to `[ ]`, and y removes the worktree, keeps branch shipped and leaves the pane open
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_d_offers_a_merged_branch_pre_checked_keeps_an_unmerged_one_and_u_undoes_nothing_after`, and for a PR's evidence `j42_d_deletes_a_branch_its_pr_merged_at_its_tip_and_keeps_one_merged_at_another_head`)

  Scenario: S2-A9 — after a removal, u undoes nothing older — d, the CLI and ADR-0020's offer alike
    Given a Card Buried by b before the removal
    When u is pressed after the removal
    Then the footer says "nothing to undo" and the Card stays Buried
    Given a Dead Card Buried by b in a dirty worktree, and ADR-0020's offer answered y
    Then git refuses, the notices say "git did not remove the worktree" and "it is still there", u says "nothing to undo", and the Card stays Buried
    And after the offer's successful removal (J12), u says "nothing to undo"
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_d_offers_a_merged_branch_pre_checked_keeps_an_unmerged_one_and_u_undoes_nothing_after`, `j42_the_offers_removal_reads_git_back_and_leaves_nothing_for_u`), `cargo test -p agentlemancer-e2e --test git_archive -- --ignored` (`j12_the_destructive_path`)

  Scenario: S2-A10 — every write's outcome follows the outcome rule, and foreign text is inert
    Given a worktree folder whose name carries an escape byte
    When git refuses to remove it (dirty) and later removes it (clean)
    Then no raw ESC reaches stdout or stderr, and each shows as <U+001B>
    Given a worktree holding one Dead Raised Card, and the data dir made unreadable (mode 0300) so the save's rename lands but its directory fsync fails
    When `gentle worktree remove` removes it
    Then it exits 1 and says "is in state.json, but saving it reported an error", and state.json shows the Card Buried
    Given git refuses a removal (dirty) and the branch is deleted beside it
    Then it says "no longer there, though agentlemancer did not delete it", never "is kept"
    Given git refuses a removal (dirty) and every later listing and ref read fails
    Then it says the removal "is unknown", "its folder is there", and "whether branch feat is still there is unknown", never "is kept"
    Given every hook git knows installed in the repository's hooks folder, each writing a marker if run
    When `gentle worktree remove <worktree> --delete-branch` removes a squash-landed feat and deletes it
    Then the marker is absent: neither `worktree remove` nor `branch -D` ran a repository hook (only create does)
    And the oracle is green — Oracle: `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_a10_foreign_text_in_the_report_and_gits_words_is_inert`, `s2_a10_a_failed_removal_whose_branch_vanished_says_so_and_never_that_it_is_kept`, `s2_a10_a_failed_removal_whose_listing_and_branch_cannot_be_read_says_unknown`, `s2_a10_neither_write_of_a_removal_runs_a_repository_hook`), `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored` (`j42_a_bury_whose_save_reports_an_error_says_what_state_json_shows`)

  Scenario: S2-A11 — the battery and the journey are green, and the documents are true
    Then tests, clippy with zero warnings, rustfmt and rustdoc pass, J42 passes, `gentle --help` names `worktree remove <path> [--delete-branch]`, the `?` table names `d`, and AGENTS.md, README.md, CONTEXT.md and docs/ARCHITECTURE.md describe the code after the last change
    And the oracle is green — Oracle: `scripts/battery-test.sh`, `cargo test -p agentlemancer-e2e --test remove_journey -- --ignored`, `crates/agentlemancer/tests/worktree_remove_cli.rs` (`s2_help_names_worktree_remove`)

  # ---- The cockpit keys `n` (create a worktree) and `s` (Summon lands with the worktree)
  # (ADR-0044). The journeys run a real agentlemancer in a private headless WezTerm window 92
  # columns wide, over a repository `proj` whose worktrees go to the default `{parent}/proj-<slug>`.

  Scenario: S3-A1 — n opens the name field from any row of a repository project; esc writes nothing
    Given a repository project with a linked worktree feat and a Dead agent in its main checkout
    When n is pressed on the project's header, on ψ feat's row, and on the agent's row
    Then each time a field titled "new worktree in proj" opens, takes a typed name, and esc closes it
    And no worktree, branch or folder has appeared
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/create_key.rs` (`a1_n_opens_the_name_field_naming_the_project_from_its_header_worktree_and_agent_rows`), `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_n_opens_the_name_field_on_every_row_of_a_repository_project_and_esc_writes_nothing`)

  Scenario: S3-A2 — n on a project that is no repository says why and opens nothing
    When n is pressed on a plain folder's header or row, on ~, on (no folder) or its agent, on a bare hub's header, its bare row or its linked worktree
    Then no field opens, and the footer says "n creates a worktree in a git repository — this Crypt is a plain folder", "… — ~ is not one", "… — (no folder) is not one" or "n creates a worktree beside a main checkout — a bare repository has none"
    And with nothing selected it says "n creates a worktree — select a Crypt's row first"
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/create_key.rs` (`a2_n_on_a_project_that_is_no_repository_says_why_and_opens_nothing`)

  Scenario: S3-A3 — a new name branches from the base, an existing local branch is checked out; each says which
    Given proj with a local branch ready checked out nowhere
    When n, "fix-1" and enter are pressed
    Then proj-fix-1 is a worktree on a new branch fix-1 at main's tip, and the footer says `created the branch "fix-1" from the base main`
    When n, "ready" and enter are pressed
    Then proj-ready is a worktree on ready, unmoved, and the footer says `checked out the existing branch "ready"`
    And both rows ψ fix-1 and ψ ready appear
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_n_creates_from_the_base_or_checks_out_a_local_branch_and_the_summon_picker_follows`)

  Scenario: S3-A4 — an empty name and an existing target keep the field open with the reason
    When enter is pressed on an empty name
    Then the field stays open and says "the branch name is empty — name the branch the worktree is for; nothing was created"
    Given a folder already at proj-taken
    When "taken" and enter are typed
    Then the field stays open and says `<proj-taken> already exists — [worktrees] path puts the branch "taken" there; nothing was created`, and no worktree, branch or folder appeared
    When " fix-1" (a leading space) and enter are typed
    Then the name stays verbatim, the field stays open and says `" fix-1" is not a valid branch name (git check-ref-format refused it) — nothing was created`, and no trimmed fix-1 branch or worktree appeared
    Given `[worktrees] path = "{parent}/wt-{repo}-{slug}"`
    Then the existing target and the created worktree sit at wt-proj-<name>, and no proj-<name> folder appears
    And the name corrected to "free", enter creates wt-proj-free
    And Backspace removes one character of the name, characters typed while a creation runs are ignored, and a typed bidi control is drawn as `<U+202E>`, never dropped
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/create_key.rs` (`a4_enter_on_an_empty_name_keeps_the_field_open_with_the_refusals_own_sentence`, `backspace_removes_one_character_of_the_name_not_the_whole_name`, `a_creating_field_freezes_the_submitted_name_and_only_esc_acts`, `a_typed_bidi_control_is_drawn_inert_and_never_dropped_or_raw`), `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_an_empty_name_and_an_existing_target_keep_the_field_open_and_write_nothing`)

  Scenario: S3-A5 — a failing post-checkout hook is reported inert with what the read-back found
    Given proj's post-checkout hook writes "hook says ESC[31mred" to stderr and exits 3
    When n, "hooked" and enter are pressed
    Then the footer says "new worktree: git created the worktree at", no Summon picker opens, and the field is closed
    And the notices say "then exited with status 3", "the worktree is there and its setup may be incomplete", "what git and its hooks wrote:" and "hook says <U+001B>[31mred<U+001B>[0m", with no raw escape on screen
    And ψ hooked's row appears
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_a_failing_post_checkout_hook_is_reported_inert_with_what_the_read_back_found`)

  Scenario: S3-A6 — after a creation the Summon picker opens; enter lands a titled new tab, esc leaves the worktree
    Given each Harness's [programs] path is a stand-in that names itself
    When fix-1 has been created
    Then the Summon picker is open at proj-fix-1, and enter starts Claude Code's stand-in in a new tab of its own titled "ψ fix-1", its pane active
    When ready has been created
    Then esc closes the picker and no pane is started
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_n_creates_from_the_base_or_checks_out_a_local_branch_and_the_summon_picker_follows`)

  Scenario: S3-A7 — s on a worktree row lands with it; a parked place is never chosen
    Given worktrees alpha (no place), beta (one place), gamma (two places and one parked) and delta (one place and one parked)
    When s and enter are pressed on each row
    Then alpha's agent opens a new tab titled "ψ alpha"; beta's and delta's split beside their one place in its tab
    And gamma's opens the place picker "summon in proj-gamma" listing its two places and not the parked one, and the place chosen with j and enter gets the split
    And t and w in the Summon picker still mean a new tab and a new window
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/summon_landing.rs` (`a7_no_place_one_place_or_one_beside_a_parked_one_decide_at_once_without_the_place_picker`, `a7_two_places_open_the_place_picker_without_the_parked_one_and_enter_lands_the_choice`, `a7_t_and_w_keep_their_meaning_on_a_worktree_row`), `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_s_on_a_worktree_row_lands_with_it_by_its_places_and_never_beside_a_parked_one`)

  Scenario: S3-A7b — s beside a place in another window takes the user along, and two fresh `list-clients` readings say what the client reports, never "raised"
    Given worktree epsilon's one place is in a second window, and the WezTerm bridge (v5) is installed in the sandbox's config
    When s and enter are pressed on epsilon's row
    Then the agent splits beside the place in that window, and the footer says WezTerm was asked to raise it, never that it was raised
    And when two consecutive fresh `list-clients` readings then name the new pane, the footer says its client reports that pane focused — never that WezTerm raised the window (ADR-0038's amendment: no `list-clients` reading proves a window is in front)
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_s_beside_a_place_in_another_window_asks_the_bridge_and_two_fresh_readings_report_the_pane_focused`)

  Scenario: S3-A8 — the cockpit answers input while a creation's hook runs
    Given proj's post-checkout hook waits until the test releases it
    When n, "slow" and enter are pressed
    Then the field says it is creating, esc hides it, and ? opens the key map naming n, all before the creation finishes
    And once released the footer says `created the branch "slow" from the base main`, ψ slow appears, and no picker opens for the field that was closed
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_the_cockpit_answers_input_while_a_creations_hook_runs`)

  Scenario: S3-A8b — a creation outlives its caller: quitting while the hook runs cuts no setup short
    Given a repository whose post-checkout hook is held until the test releases it, then writes to its stdout and stderr and sets the worktree up
    When the caller of the real GitWorktreeCreator exits while the hook is held, without joining the creation's thread
    And the hook is released
    Then both of the hook's writes succeed (no closed pipe, no SIGPIPE), its setup is in the new worktree, and git lists the worktree
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/creation_outlives_its_caller.rs` (`a_creation_whose_caller_quits_while_its_hook_runs_still_writes_its_output_and_finishes_its_setup`)

  Scenario: S3-A8c — no removal is decided while the cockpit creates a worktree
    Given proj has linked worktrees old and spare with a Dead agent in each, and proj's post-checkout hook waits until the test releases it and then writes its setup into the new worktree
    And n, "slow" and enter were pressed and esc hid the field while the hook waits
    When d is pressed on ψ slow's row
    Then the footer says "agentlemancer is still creating the worktree slow", no dialog opens, and proj-slow is still there
    When the first Dead agent is Buried
    Then the Bury's line says u to undo and no removal is offered for its worktree
    When the hook is released
    Then the hook's setup is in proj-slow, git lists it, and old and spare are still there
    And b on the other Dead agent offers the removal of its worktree, and d on ψ slow opens its dialog: no removal was held for any reason but the creation
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_no_removal_is_decided_while_a_creations_hook_runs_and_both_doors_open_after_it`)

  Scenario: S3-A3b — a creation whose tab title cannot be read says so at every width
    Given a clean creation whose worktree listing for the title failed
    Then the footer at 40, 92 and 187 columns says "tab title unknown" ahead of the case words, the notices carry the listing's error, inert, and the Summon picker's tab keeps WezTerm's title
    And with git refusing the title's read after a real creation, the footer says "tab title unknown" and the worktree is listed
    And with WezTerm refusing `set-tab-title`, the landing says `WezTerm did not title it "ψ stuck"` and the new tab's listed title is not `ψ stuck`
    And the oracle is green — Oracle: `crates/agentlemancer/src/run.rs` inline (`settle_creation_says_the_tab_title_is_unknown_at_every_width`), `cargo test -p agentlemancer-e2e --test create_journey -- --ignored` (`j43_n_creates_from_the_base_or_checks_out_a_local_branch_and_the_summon_picker_follows`)

  Scenario: S3-A9 — the journey runs end to end at 92 columns
    Then J43's journeys for S3-A1, S3-A3, S3-A6 and S3-A7 pass in a private headless WezTerm window 92 columns wide
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test create_journey -- --ignored`

  Scenario: S3-A10 — the battery and the journey are green, the ? table names n, and the documents are true
    Then tests, clippy with zero warnings, rustfmt and rustdoc pass, J43 passes, the ? table names n in both vocabularies, and AGENTS.md, README.md, CONTEXT.md and docs/ARCHITECTURE.md describe the code after the last change
    And the oracle is green — Oracle: `scripts/battery-test.sh`, `cargo test -p agentlemancer-e2e --test create_journey -- --ignored`, `crates/agentlemancer-ui/tests/create_key.rs` (`a10_the_key_map_names_n_in_both_vocabularies_and_the_help_overlay_draws_it`)

  # ---- Sweep (`R`) and the Spell's input (`# agentlemancer: input`, `$AGENTLEMANCER_INPUT`)
  # (ADR-0045). The sweep journeys run a real agentlemancer in a private headless WezTerm window 92
  # columns wide over a repository `j44` whose linked worktrees are `j44-<branch>` (short name
  # `<branch>`).

  Scenario: S4-A1 — R on a repository header pre-checks only proof and gives no box to what may not go
    Given j44's worktrees: shipped (one own commit, squash-merged into main), closed (unmerged; the stand-in gh reports PR #13 closed without merging), pruned (unmerged; its upstream origin/pruned deleted, as a fetch --prune leaves it), fresh (no commits of its own), busy (a living agent in it), dirty (an untracked file)
    When R is pressed on j44's header
    Then shipped's row reads "[x]" and its second line "merged: landed on main — branch shipped goes with it"
    And closed's reads "[ ]" and "PR #13 is closed without merging — branch closed is kept"
    And pruned's reads "[ ]" and "its upstream origin/pruned is gone (as of the last fetch) — branch pruned is kept"
    And fresh's reads "[ ]" and "not proven merged: it has no commits of its own — branch fresh is kept"
    And the main checkout, busy and dirty have no box, saying "the main checkout is never removed", "an agent is still working in it — Slay it first" and "it has uncommitted changes"
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_r_pre_checks_only_proof_and_gives_no_box_to_what_may_not_go`), `crates/agentlemancer-ui/tests/sweep_key.rs` (`a1_r_on_a_repository_header_puts_its_worktree_rows_into_sweep_with_boxes_reading`)

  Scenario: S4-A2 — space and a click toggle a box; esc leaves and nothing is written
    Given j44 is in sweep
    When space is pressed on closed's row, then closed's row is clicked
    Then its box reads "[x]", then "[ ]"
    And space on dirty's row changes no box
    When esc is pressed
    Then no row draws a box, and j44's worktrees, branches, folders and state.json are as they were
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_space_and_a_click_toggle_and_esc_leaves_with_nothing_written`), `crates/agentlemancer-ui/tests/sweep_key.rs` (`a2_esc_leaves_the_sweep_and_the_list_draws_no_box`)

  Scenario: S4-A2b — R on a folded repository header shows its rows for the sweep only; esc folds it again and nothing is written
    Given j44's header is folded (its worktree rows are not drawn)
    When R is pressed on j44's header
    Then j44's worktree rows are drawn with their boxes, and no fold is written
    When esc is pressed
    Then j44's worktree rows are gone again, its header still folded, and state.json is as it was
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_r_on_a_folded_header_sweeps_without_changing_the_fold`), `crates/agentlemancer-ui/tests/sweep_key.rs` (`a2b_r_on_a_folded_header_shows_its_rows_for_the_sweep_and_esc_folds_it_again`)

  Scenario: S4-A3 — enter asks one Yes/No naming the count and the branches that go; No writes nothing
    Given j44 is in sweep with only shipped checked
    When enter is pressed
    Then one dialog asks `Delete 1 worktree of "j44"? Yes / No` and says "branches that go: shipped"
    When n is pressed
    Then the dialog closes, shipped's box still reads "[x]", and nothing is written
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_enter_asks_once_naming_the_count_and_the_branches_and_no_writes_nothing`)

  Scenario: S4-A3b — a question or a report of a hundred rows is readable to its last line
    Given a confirmation naming 120 open panes, and 100 degraded notices, in a 24-line pane 40, 92 and 187 columns wide
    When j, PageDown or End is pressed
    Then the last open pane and the last notice are drawn, k, PageUp or Home comes back to the first, and y, n and esc still answer at any scroll position
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/sweep_key.rs` (`a3b_a_long_confirmation_scrolls_to_its_last_line_at_every_width`, `a4b_the_notices_overlay_scrolls_to_its_last_notice_at_every_width`)

  Scenario: S4-A4 — Yes removes every checked worktree as d would, the rows after a refused one still go, and each row is reported from the re-observation
    Given j44's worktrees alpha (landed), beta (unmerged, an open pane in it) and gamma (landed, a Dead Raised Card in it), alpha's and gamma's pre-checked and beta's checked with space
    When enter is pressed
    Then the dialog asks `Delete 3 worktrees of "j44"? Yes / No` and says "branches that go: alpha, gamma", "branches kept: beta", "1 open pane stays" and "1 Dead Card in them is Buried with them"
    When y is pressed, and alpha — the first row — gains an untracked file while git's removal of it is held
    Then alpha is still there with its branch, and the rows after it, beta and gamma, are both gone: gamma's branch is deleted, beta's kept, gamma's Card is Buried, and beta's pane is still open
    And the footer says "swept j44: 2 of 3 worktrees removed — ! for details", and the notices' last sweep section says, for alpha, "git did not remove the worktree" with git's own "contains modified or untracked files", and for beta and gamma "removed the worktree"
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_yes_removes_each_checked_row_as_d_would_reports_each_and_answers_keys_meanwhile`)

  Scenario: S4-A4b — a clean sweep keeps its per-row report too
    Given j44's worktrees shipped and landed, both landed and both pre-checked
    When enter and y are pressed
    Then both worktrees and both branches are gone, the footer says "swept j44: 2 of 2 worktrees removed — ! for details", and ! lists "last sweep" with, for each row, "removed the worktree" and "deleted branch"
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_a_clean_sweep_keeps_its_per_row_report_under_the_notices`)

  Scenario: S4-A5 — R off a repository header says why and does nothing
    When R is pressed on a worktree row, an agent row, a plain-folder project's header, ~'s header and (no folder)'s header
    Then each says "R sweeps a Crypt's worktrees — select its header first", or "R sweeps the worktrees of a git repository — " with "this Crypt is a plain folder", "~ is not one" or "(no folder) is not one", asks nothing of the shell, and no box is drawn
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/sweep_key.rs` (`a5_r_off_a_repository_header_says_why_and_does_nothing`)

  Scenario: S4-A6 — the cockpit answers input while a sweep of several rows runs
    Given git's removal of alpha is held until the test releases it
    When the sweep of S4-A4 is under way
    Then the footer says "sweeping j44", ? opens the key map within two seconds and esc closes it, all before alpha's removal is released
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey -- --ignored` (`j44_yes_removes_each_checked_row_as_d_would_reports_each_and_answers_keys_meanwhile`)

  Scenario: S4-A7 — a Spell with the input header prompts with its label and receives the typed line
    Given the Spell "ticket" begins `# agentlemancer: input "Ticket or URL"` and runs `gentle worktree add "$AGENTLEMANCER_INPUT"` in proj, recording what it received
    Then the Spellbook's row reads "[input: Ticket or URL]" and gentle doctor says `castable, takes input "Ticket or URL"`
    When enter is pressed on it
    Then a field labelled "Ticket or URL" opens and nothing has run
    When esc is pressed
    Then the list is back and nothing has run
    When enter, "PROJ-123" and enter are pressed
    Then the Spell received "PROJ-123" in AGENTLEMANCER_INPUT and git lists the worktree gentle worktree add printed
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test spell_input_journey -- --ignored` (`j45_an_input_spell_prompts_with_its_label_and_receives_the_line`), `crates/agentlemancer/tests/spell_input_doctor.rs` (`doctor_says_which_spells_take_input`)

  Scenario: S4-A8 — a Spell without the header casts in one key and never receives AGENTLEMANCER_INPUT
    Given agentlemancer itself runs with AGENTLEMANCER_INPUT=inherited-from-agentlemancer
    When enter is pressed on a Spell with no header
    Then it runs at once, with no field, and its environment holds no AGENTLEMANCER_INPUT
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test spell_input_journey -- --ignored` (`j45_a_spell_without_the_header_casts_in_one_key_and_never_receives_agentlemancer_input`)

  Scenario: S4-A9 — a malformed header is a diagnostic, and foreign text is shown inert
    Given a Spell whose header is `# agentlemancer: input Ticket` and one whose label holds ESC and U+202E
    Then the first's row reads "[bad header]", enter on it shows `cannot start: line 2 is not` and nothing runs, and gentle doctor says the same
    And the second's label is drawn with <U+001B> and <U+202E>, a typed U+202E is drawn as <U+202E>, and the Spell receives the typed characters as they were typed
    And a header over 64 characters, two header lines and a header on line 17 are told apart by gentle doctor, and no Spell is run to read its header
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test spell_input_journey -- --ignored` (`j45_a_malformed_header_is_a_diagnostic_and_foreign_text_is_inert`), `crates/agentlemancer/tests/spell_input_doctor.rs` (`a_malformed_or_over_long_header_is_a_diagnostic_and_a_hostile_label_is_inert`, `a_header_line_past_line_sixteen_is_not_read_and_no_spell_is_executed_to_read_it`)

  Scenario: S4-A9b — a header the read window cuts off is a diagnostic, never "no header"
    Given a Spell whose header is `# agentlemancer: input "` followed by 5000 characters, one whose second header is cut that way after a valid first, one whose `# agentlemancer` is cut at byte 4096, and headers whose newline is byte 4095, byte 4096, and a header that begins at byte 4096
    Then the first three read "cannot start: line N, an agentlemancer header, is cut off by the 4096-byte read limit" and are not castable, the header whose newline is byte 4095 is castable and takes its input, the one whose newline is byte 4096 is cut off, and the one beginning at byte 4096 is not read
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_input_doctor.rs` (`a_header_cut_by_the_read_limit_is_a_diagnostic_never_a_cast_without_input`, `a_header_on_the_edge_of_the_read_window_is_read_or_cut_exactly_as_its_bytes_say`)

  Scenario: S4-A10 — the journeys run end to end
    Then J44 passes at 92 columns over real git worktrees with the stand-in gh, and J45 passes with a Spell that runs gentle worktree add "$AGENTLEMANCER_INPUT"
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test sweep_journey --test spell_input_journey -- --ignored`

  Scenario: S4-A11 — the battery and the journeys are green, the ? table names R, and the documents are true
    Then tests, clippy with zero warnings, rustfmt and rustdoc pass, J44 and J45 pass, the ? table names R in both vocabularies, and AGENTS.md, README.md, CONTEXT.md, docs/ARCHITECTURE.md and docs/PRINCIPLES.md describe the code after the last change
    And the oracle is green — Oracle: `scripts/battery-test.sh`, `cargo test -p agentlemancer-e2e --test sweep_journey --test spell_input_journey -- --ignored`, `crates/agentlemancer-ui/tests/sweep_key.rs` (`a11_the_key_map_names_r_in_both_vocabularies`)
