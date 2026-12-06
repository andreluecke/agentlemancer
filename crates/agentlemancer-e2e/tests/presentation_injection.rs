//! The tests-only presentation's injection composes with the configs tests really write (P7,
//! ADR-0051; critic D5): every composed text is read by the **built binary's own parser**
//! (`agentlemancer doctor`'s `== Config ==` rows), so a doubled `[theme]` table, a lost palette or a
//! mode that did not land is a failure here and not a silent wrong-theme run of the whole battery.
//!
//! Hermetic and not `#[ignore]`d: no mux is started; `env_clear` and a private HOME, XDG, data,
//! config and omp dir; a `PATH` of `ps` and `git` only.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use agentlemancer_e2e::bounded::run_bounded;
use agentlemancer_e2e::{Presentation, find_agentlemancer_bin, inject_presentation};

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// `agentlemancer doctor`'s report for `toml` as the only config, in a private home.
fn doctor(toml: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in ["ps", "git"] {
        if let Some(real) = which(tool) {
            std::os::unix::fs::symlink(real, bin.join(tool)).unwrap();
        }
    }
    for sub in ["config", "xdg-config", "xdg-data", "data", "omp"] {
        fs::create_dir_all(root.join(sub)).unwrap();
    }
    fs::write(root.join("config/config.toml"), toml).unwrap();
    let mut command = Command::new(find_agentlemancer_bin().unwrap());
    command
        .arg("doctor")
        .env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("PI_CODING_AGENT_DIR", root.join("omp"))
        .env("AGENTLEMANCER_DATA_DIR", root.join("data"))
        .env("AGENTLEMANCER_CONFIG_DIR", root.join("config"))
        .env("PATH", &bin)
        .current_dir(root);
    // Its own process group, null stdin, output drained while it runs, killed and reaped past 120 s.
    let output = run_bounded(command, "agentlemancer doctor", Duration::from_secs(120)).unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The text after `<label>:` on the one row of `report` that has it.
fn row(report: &str, label: &str) -> String {
    let head = format!("{label}:");
    let found: Vec<String> = report
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix(&head))
        .map(|value| value.trim().to_owned())
        .collect();
    assert_eq!(found.len(), 1, "one `{head}` row in:\n{report}");
    found.into_iter().next().unwrap()
}

/// P7 (critic D5): configs that spell the palette in every valid way the table form allows keep the
/// palette and gain the requested mode, for both modes.
#[test]
fn p7_the_composed_config_keeps_the_palette_and_carries_the_mode() {
    let spellings = [
        "[theme] # existing palette\nname = \"votive\"\n",
        "[ theme ]\nname = \"votive\"\n",
        "[\"theme\"]\nname = \"votive\"\n",
        "theme.name = \"votive\"\n",
        "theme.name = \"votive\"\n[list]\nanimation = \"off\"\n",
        "[list]\nanimation = \"off\"\n[theme]\nname = \"votive\"\n",
    ];
    for toml in spellings {
        for presentation in [Presentation::Plain, Presentation::Immersive] {
            let composed = inject_presentation(toml, Some(presentation));
            let report = doctor(&composed);
            assert_eq!(
                row(&report, "theme mode"),
                presentation.key(),
                "{toml:?} → {composed:?}\n{report}"
            );
            assert!(
                row(&report, "theme.name").starts_with("votive"),
                "{toml:?} keeps its palette → {composed:?}\n{report}"
            );
        }
    }
}

/// P7: a config with no theme at all, and one with only a customization sub-table, gain the mode.
#[test]
fn p7_a_config_without_a_theme_table_gains_the_mode() {
    for toml in [
        "",
        "[list]\nanimation = \"off\"\n",
        "[theme.harnesses.cc]\nclass = \"Ranger\"\n",
    ] {
        for presentation in [Presentation::Plain, Presentation::Immersive] {
            let composed = inject_presentation(toml, Some(presentation));
            let report = doctor(&composed);
            assert_eq!(
                row(&report, "theme mode"),
                presentation.key(),
                "{toml:?} → {composed:?}\n{report}"
            );
        }
    }
}

/// P7: a test that spells its own mode keeps it, whatever mode is requested.
#[test]
fn p7_a_config_that_spells_its_own_mode_is_kept() {
    for (toml, mode) in [
        ("[theme]\nmode = \"plain\"\n", "plain"),
        (
            "theme.mode = \"plain\"\n[list]\nanimation = \"off\"\n",
            "plain",
        ),
        // Valid spellings of the same keys (critic D8): decoded escapes and an inline table.
        ("[\"th\\u0065me\"]\n\"mo\\u0064e\" = \"plain\"\n", "plain"),
        ("\"th\\u0065me\".\"mo\\u0064e\" = \"plain\"\n", "plain"),
        ("theme = { name = \"votive\", mode = \"plain\" }\n", "plain"),
        ("theme = {\"mo\\u0064e\" = \"plain\"}\n", "plain"),
    ] {
        assert_eq!(
            inject_presentation(toml, Some(Presentation::Immersive)),
            toml
        );
        assert_eq!(row(&doctor(toml), "theme mode"), mode, "{toml:?}");
    }
}

/// P7 (critic D8): the table spelled with a decoded escape, and the theme as an inline table with no
/// mode of its own, are the theme table too — the mode lands in it, the palette is kept, and the
/// built parser sees one `[theme]`, not a duplicate.
#[test]
fn p7_escaped_keys_and_an_inline_theme_table_gain_the_mode_and_keep_the_palette() {
    for toml in [
        "[\"th\\u0065me\"]\nname = \"votive\"\n",
        "[\"th\\u0065me\"]\n\"na\\u006De\" = \"votive\"\n",
        "\"th\\u0065me\".name = \"votive\"\n[list]\nanimation = \"off\"\n",
        "theme = { name = \"votive\" }\n",
        "theme={name=\"votive\"}\n[list]\nanimation = \"off\"\n",
        "\"theme\" = { name = \"votive\", harnesses = { cc = { class = \"Ranger\" } } }\n",
    ] {
        for presentation in [Presentation::Plain, Presentation::Immersive] {
            let composed = inject_presentation(toml, Some(presentation));
            let report = doctor(&composed);
            assert_eq!(
                row(&report, "theme mode"),
                presentation.key(),
                "{toml:?} → {composed:?}\n{report}"
            );
            assert!(
                row(&report, "theme.name").starts_with("votive"),
                "{toml:?} keeps its palette → {composed:?}\n{report}"
            );
        }
    }
    // An empty inline theme: the mode lands in it.
    for presentation in [Presentation::Plain, Presentation::Immersive] {
        let composed = inject_presentation("theme = {}\n", Some(presentation));
        assert_eq!(
            row(&doctor(&composed), "theme mode"),
            presentation.key(),
            "{composed:?}"
        );
    }
}

/// P7 (review F-3): a multi-line string holding an escaped `\"""` (or a literal one holding a
/// backslash) does not end where the scanner once thought, so the config is read, the mode lands in
/// the real `[theme]` table and the built parser reports it — in both presentations, never the
/// default left in place by a config the injector gave up on.
#[test]
fn p7_escaped_multiline_strings_do_not_defeat_the_injection() {
    for toml in [
        "[list]\nnote = \"\"\"a \\\"\"\" b\"\"\"\n[theme]\nname = \"votive\"\n",
        "[list]\nnote = \"\"\"\nline \\\"\"\"\n[theme]\nmode = \"x\"\n\"\"\"\n[theme]\nname = \"votive\"\n",
        "[list]\nnote = '''a \\'''\n[theme]\nname = \"votive\"\n",
        "theme = { name = \"votive\", note = \"\"\"x \\\"\"\" y\"\"\" }\n",
    ] {
        for presentation in [Presentation::Plain, Presentation::Immersive] {
            let composed = inject_presentation(toml, Some(presentation));
            let report = doctor(&composed);
            assert_eq!(
                row(&report, "theme mode"),
                presentation.key(),
                "{toml:?} → {composed:?}\n{report}"
            );
            assert!(
                row(&report, "theme.name").starts_with("votive"),
                "{toml:?} keeps its palette → {composed:?}\n{report}"
            );
        }
    }
}
