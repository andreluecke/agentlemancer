//! Test-only: runs one inline test of an adapter that inherits its environment (`worktree_remove`,
//! `worktree_prune`) inside a child of the test binary with a **cleared, explicitly rebuilt**
//! environment whose `HOME`, the four XDG roots and `PI_CODING_AGENT_DIR` are the fixture's own
//! directories, so nothing of the operator's roots can reach the adapter's child however the suite
//! is launched.

use std::path::{Path, PathBuf};

/// Set (to the fixture's root) only in the isolated child.
const ROOT_VARIABLE: &str = "AGENTLEMANCER_ISOLATED_TEST_ROOT";

/// The six roots the isolated child holds, as `(variable, directory under the root)`.
const ROOTS: [(&str, &str); 6] = [
    ("HOME", "home"),
    ("XDG_CONFIG_HOME", "xdg/config"),
    ("XDG_DATA_HOME", "xdg/data"),
    ("XDG_CACHE_HOME", "xdg/cache"),
    ("XDG_STATE_HOME", "xdg/state"),
    ("PI_CODING_AGENT_DIR", "omp"),
];

/// In the outer test process: re-runs `module_path::name` in the isolated child, asserts it
/// passed, and returns `None` (the caller returns). In the child: returns the fixture's root.
///
/// `module_path` is `module_path!()` of the calling test module; its crate prefix is dropped to
/// form libtest's own name for the test.
pub(crate) fn isolated(module_path: &str, name: &str) -> Option<PathBuf> {
    if let Ok(root) = std::env::var(ROOT_VARIABLE) {
        return Some(PathBuf::from(root));
    }
    let root = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a fixture root: {error}"));
    let mut command = std::process::Command::new(
        std::env::current_exe().unwrap_or_else(|error| panic!("this test binary: {error}")),
    );
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(ROOT_VARIABLE, root.path());
    // Hostile relocation variables the adapters must strip from their own child.
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_CEILING_DIRECTORIES",
    ] {
        command.env(variable, "/nonexistent/relocated");
    }
    for (variable, under) in ROOTS {
        let directory = root.path().join(under);
        std::fs::create_dir_all(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        command.env(variable, directory);
    }
    let within = module_path
        .split_once("::")
        .map_or(module_path, |(_, rest)| rest);
    let output = command
        .args(["--exact", &format!("{within}::{name}"), "--test-threads=1"])
        .output()
        .unwrap_or_else(|error| panic!("the isolated child: {error}"));
    assert!(
        output.status.success(),
        "{within}::{name} in its isolated environment:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // `--exact` of a name that does not exist passes with zero tests: say so.
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "the isolated child ran no test named {within}::{name}"
    );
    None
}

/// Asserts that `env` (an `env` dump taken by the adapter's own child) holds exactly the fixture's
/// six roots under `root`.
pub(crate) fn assert_child_roots(env: &str, root: &Path) {
    for (variable, under) in ROOTS {
        let expected = format!("{variable}={}", root.join(under).display());
        assert!(
            env.lines().any(|line| line == expected),
            "the adapter's child must hold {expected}:\n{env}"
        );
    }
}
