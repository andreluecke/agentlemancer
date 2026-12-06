//! A16–A19: the generated module (bridge v6)'s focus-request escape, version line and focus token, and its
//! ownership-safe one-file Integration, upgraded in place across generations. What the module does — the geometry
//! heal, its gates, the focus request's token and domain gates, no feed — is executed under `WezTerm`'s own Lua in
//! `crates/agentlemancer-e2e/tests/bridge_lua.rs`; no assertion here reads the module's source for a shape.
//!
//! Bridge v6 (`ADR-0025`'s 2026-12-03 amendment) embeds a per-install focus token: `MODULE_TEMPLATE` carries one
//! placeholder, `render_module` fills it, install draws the token from an `EntropySource` (kept across a reinstall)
//! and writes the module mode `0600`, and a focus request carries the token the installed module holds.
#![expect(
    clippy::expect_used,
    reason = "acceptance fixtures fail immediately when their private files cannot be prepared"
)]

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::PaneId;
use agentlemancer_system::bridge::{
    BridgeError, BridgeIntegration, FOCUS_REQUEST_SINCE, FOCUS_USER_VAR, FocusToken,
    MODULE_FILE_NAME, MODULE_MARKER, MODULE_TEMPLATE, MODULE_VERSION, MODULE_VERSION_LINE,
    focus_request_escape, installed_focus_token, is_current_module, module_focus_token,
    module_version, quote_lua_path, render_module,
};
use agentlemancer_system::spell::EntropySource;
use tempfile::TempDir;

/// The bytes every test install draws its token from.
const TOKEN_BYTES: [u8; 16] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
];

/// An entropy source that always yields the same bytes, so a planned module is known in advance.
struct Fixed([u8; 16]);

impl EntropySource for Fixed {
    fn nonce(&mut self) -> io::Result<[u8; 16]> {
        Ok(self.0)
    }
}

/// An entropy source that always fails: a plan that does not need a fresh token never asks it.
struct Broken;

impl EntropySource for Broken {
    fn nonce(&mut self) -> io::Result<[u8; 16]> {
        Err(io::Error::other("no entropy"))
    }
}

fn entropy() -> Fixed {
    Fixed(TOKEN_BYTES)
}

fn token() -> FocusToken {
    FocusToken::from_bytes(TOKEN_BYTES)
}

/// The module a test install writes.
fn installed_module() -> String {
    render_module(&token())
}

/// The one place the adapter is constructed: the config directory alone (the module writes no feed).
/// Every test below goes through it.
fn new_integration(config_dir: PathBuf) -> BridgeIntegration {
    BridgeIntegration::new(config_dir)
}

fn integration(root: &TempDir) -> BridgeIntegration {
    new_integration(root.path().join("config/agentlemancer"))
}

fn module_dir(root: &TempDir) -> PathBuf {
    root.path().join("config/agentlemancer/wezterm")
}

fn module_path(root: &TempDir) -> PathBuf {
    module_dir(root).join(MODULE_FILE_NAME)
}

fn dir_entries(dir: &Path) -> Vec<OsString> {
    std::fs::read_dir(dir)
        .expect("module directory")
        .map(|entry| entry.expect("entry").file_name())
        .collect()
}

#[test]
fn a16_fresh_changed_and_matching_destinations_produce_honest_one_file_plans() {
    let root = TempDir::new().expect("temp dir");
    let bridge = integration(&root);
    let fresh = bridge.plan_install(&mut entropy()).expect("fresh plan");
    assert_eq!(fresh.writes.len(), 1);
    assert_eq!(fresh.writes[0].path, module_path(&root));
    assert_eq!(fresh.writes[0].before, None);
    assert_eq!(fresh.writes[0].after, installed_module());
    assert!(
        !fresh
            .writes
            .iter()
            .any(|write| write.path.ends_with(".wezterm.lua"))
    );

    std::fs::create_dir_all(module_path(&root).parent().expect("parent")).expect("parent");
    std::fs::write(module_path(&root), format!("{MODULE_MARKER}old\n")).expect("old owned module");
    let changed = bridge
        .plan_install(&mut entropy())
        .expect("owned differing plan");
    assert_eq!(
        changed.writes[0].before.as_deref(),
        Some("-- agentlemancer bridge vold\n")
    );

    // A matching module keeps its token: nothing to write, and no fresh token is drawn.
    std::fs::write(module_path(&root), installed_module()).expect("matching module");
    assert!(
        bridge
            .plan_install(&mut Broken)
            .expect("matching plan")
            .is_already_installed()
    );

    // A hand-edited v6 module is rewritten with the token it already carries.
    std::fs::write(
        module_path(&root),
        format!("{}-- hand edit\n", installed_module()),
    )
    .expect("hand-edited module");
    let rewrite = bridge.plan_install(&mut Broken).expect("hand-edit plan");
    assert_eq!(rewrite.writes.len(), 1);
    assert_eq!(rewrite.writes[0].after, installed_module());
}

/// Two installs draw two tokens: the token is the install's own, not the build's.
#[test]
fn a16_each_fresh_install_draws_its_own_token() {
    let first = TempDir::new().expect("temp dir");
    let second = TempDir::new().expect("temp dir");
    let one = integration(&first)
        .plan_install(&mut Fixed([0x11; 16]))
        .expect("first plan");
    let two = integration(&second)
        .plan_install(&mut Fixed([0x22; 16]))
        .expect("second plan");
    assert_eq!(
        module_focus_token(one.writes[0].after.as_bytes()),
        Some(FocusToken::from_bytes([0x11; 16]))
    );
    assert_eq!(
        module_focus_token(two.writes[0].after.as_bytes()),
        Some(FocusToken::from_bytes([0x22; 16]))
    );
    assert_eq!(
        FocusToken::from_bytes([0x11; 16]).as_str(),
        "11111111111111111111111111111111"
    );
}

/// An entropy source that fails refuses the install before anything is written.
#[test]
fn a16_an_entropy_failure_refuses_without_writing() {
    let root = TempDir::new().expect("temp dir");
    assert!(matches!(
        integration(&root).plan_install(&mut Broken),
        Err(BridgeError::Entropy { .. })
    ));
    assert_eq!(std::fs::read_dir(root.path()).expect("root").count(), 0);
}

#[test]
fn a16_a_non_utf8_config_path_refuses_before_planning_or_writing() {
    let root = TempDir::new().expect("temp dir");
    let invalid = PathBuf::from(OsString::from_vec(vec![b'x', 0xff]));
    assert!(matches!(
        new_integration(invalid).plan_install(&mut entropy()),
        Err(BridgeError::NonUtf8Path { .. })
    ));
    assert_eq!(std::fs::read_dir(root.path()).expect("root").count(), 0);
}

#[test]
fn a16_foreign_files_directories_and_symlinks_are_never_claimed() {
    for kind in ["file", "directory", "symlink"] {
        let root = TempDir::new().expect("temp dir");
        let bridge = integration(&root);
        let path = module_path(&root);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
        match kind {
            "file" => std::fs::write(&path, "foreign\n").expect("foreign file"),
            "directory" => std::fs::create_dir(&path).expect("foreign directory"),
            "symlink" => symlink(root.path().join("elsewhere"), &path).expect("foreign symlink"),
            other => panic!("unknown fixture {other}"),
        }
        assert!(matches!(
            bridge.plan_install(&mut entropy()),
            Err(BridgeError::ForeignEntry { .. })
        ));
        assert!(matches!(
            bridge.uninstall(),
            Err(BridgeError::ForeignEntry { .. })
        ));
        assert!(
            std::fs::symlink_metadata(&path).is_ok(),
            "{kind} remains untouched"
        );
    }
}

#[test]
fn a16_apply_revalidates_and_uninstall_removes_only_a_marked_regular_file() {
    let root = TempDir::new().expect("temp dir");
    let bridge = integration(&root);
    let plan = bridge.plan_install(&mut entropy()).expect("plan");
    std::fs::create_dir_all(module_path(&root).parent().expect("parent")).expect("parent");
    std::fs::write(module_path(&root), "raced\n").expect("drift");
    assert!(matches!(
        bridge.apply(&plan),
        Err(BridgeError::PlanStale { .. })
    ));
    assert_eq!(std::fs::read(module_path(&root)).expect("kept"), b"raced\n");
    assert!(matches!(
        bridge.uninstall(),
        Err(BridgeError::ForeignEntry { .. })
    ));

    std::fs::write(
        module_path(&root),
        format!("{MODULE_VERSION_LINE}\nreturn {{}}\n"),
    )
    .expect("owned module");
    bridge.uninstall().expect("marked module removed");
    assert!(!module_path(&root).exists());
    bridge.uninstall().expect("clean uninstall is idempotent");
}

/// The module lands by same-directory replacement and only its owner can read it: the token it carries is the
/// install's secret, so the file is mode `0600` whatever mode the file it replaced had.
#[test]
fn a16_apply_lands_at_the_final_name_by_same_directory_replacement_mode_0600() {
    let root = TempDir::new().expect("temp dir");
    let bridge = integration(&root);
    let path = module_path(&root);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
    std::fs::write(&path, format!("{MODULE_MARKER}old\n")).expect("old owned module");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let plan = bridge.plan_install(&mut entropy()).expect("plan");
    let old_inode = std::fs::metadata(&path).expect("old metadata").ino();
    bridge.apply(&plan).expect("apply");
    assert_eq!(
        std::fs::read_to_string(&path).expect("module").as_str(),
        plan.writes[0].after
    );
    assert_ne!(
        std::fs::metadata(&path).expect("new metadata").ino(),
        old_inode,
        "an in-place rewrite preserves the inode; atomic rename replaces it"
    );
    assert_eq!(
        std::fs::metadata(&path).expect("new metadata").mode() & 0o777,
        0o600
    );
    assert_eq!(
        dir_entries(path.parent().expect("parent")),
        vec![OsString::from(MODULE_FILE_NAME)]
    );

    let fresh_root = TempDir::new().expect("temp dir");
    let fresh = integration(&fresh_root);
    let plan = fresh.plan_install(&mut entropy()).expect("fresh plan");
    fresh.apply(&plan).expect("fresh apply");
    assert_eq!(
        std::fs::metadata(module_path(&fresh_root))
            .expect("fresh metadata")
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn a17_one_escaper_handles_the_hostile_config_path_and_the_module_carries_only_the_token() {
    let root = TempDir::new().expect("temp dir");
    let hostile = root
        .path()
        .join("quote'\\line\ncontrol\u{0001}\u{007f}\u{202e}");
    let quoted = quote_lua_path(&hostile).expect("UTF-8 hostile path");
    assert!(quoted.contains("quote\\'\\\\line\\ncontrol\\001\\127\\226\\128\\174"));
    assert!(quoted.starts_with('\'') && quoted.ends_with('\''));
    assert!(
        !quoted.contains('\n')
            && !quoted.contains('\u{0001}')
            && !quoted.contains('\u{007f}')
            && !quoted.contains('\u{202e}')
    );
    assert_eq!(MODULE_TEMPLATE.lines().next(), Some(MODULE_VERSION_LINE));

    let plan = new_integration(hostile.clone())
        .plan_install(&mut entropy())
        .expect("hostile UTF-8 config path");
    assert_eq!(
        plan.writes[0].after,
        installed_module(),
        "no path is rendered into the module: the written bytes are the template and the token"
    );
    let quoted_module =
        quote_lua_path(&hostile.join("wezterm").join(MODULE_FILE_NAME)).expect("quote module");
    assert_eq!(
        plan.dofile_line,
        format!("local agentlemancer_bridge = dofile({quoted_module})")
    );
    assert_eq!(
        plan.apply_line,
        "agentlemancer_bridge.apply_to_config(config)"
    );
    assert_eq!(
        decode_lua_literal(&quoted_module),
        hostile.join("wezterm").join(MODULE_FILE_NAME)
    );
}

fn decode_lua_literal(literal: &str) -> PathBuf {
    let bytes = literal
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
        .expect("single-quoted Lua literal")
        .as_bytes();
    let mut decoded = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'\\' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        index += 1;
        match bytes.get(index).copied().expect("escape payload") {
            b'\\' | b'\'' => {
                decoded.push(bytes[index]);
                index += 1;
            }
            b'n' => {
                decoded.push(b'\n');
                index += 1;
            }
            b'r' => {
                decoded.push(b'\r');
                index += 1;
            }
            digit if digit.is_ascii_digit() => {
                let digits = std::str::from_utf8(&bytes[index..index + 3]).expect("decimal escape");
                decoded.push(digits.parse::<u8>().expect("byte escape"));
                index += 3;
            }
            other => panic!("unexpected Lua escape byte {other}"),
        }
    }
    PathBuf::from(String::from_utf8(decoded).expect("decoded path is UTF-8"))
}

/// Generation 4 (`ADR-0046`, the last to write the focus feed) exactly as its build generated it, placeholder
/// included.
const V4_TEMPLATE: &str = include_str!("fixtures/bridge_v4.lua");

/// Generation 5 (`ADR-0025`'s 2026-11-13 amendment: no feed, the domain gate, no token) exactly as its build
/// generated it.
const V5_TEMPLATE: &str = include_str!("fixtures/bridge_v5.lua");

/// The placeholder v4 carries.
const FEED_PLACEHOLDER: &str = "__AGENTLEMANCER_FEED__";

/// An older generation's module as an install of that time wrote it: the template with a feed path rendered in
/// (v5 has none, so it is its template).
fn old_module(template: &str) -> String {
    template.replacen(
        FEED_PLACEHOLDER,
        &quote_lua_path(Path::new("/data/agentlemancer/bridge/focus.jsonl")).expect("UTF-8 path"),
        1,
    )
}

/// The escape Jump writes to agentlemancer's own terminal is byte-exact: `OSC 1337 ; SetUserVar =
/// <name> = <base64 of "<token>:<decimal pane id>"> BEL` — `ESC` and `BEL` the only control bytes,
/// the rest printable ASCII (`ADR-0036` B3, the value amended by `ADR-0025`'s 2026-12-03 note).
#[test]
fn a18_the_focus_request_escape_is_byte_exact() {
    assert_eq!(token().as_str(), "000102030405060708090a0b0c0d0e0f");
    for (pane, encoded) in [
        (7, "MDAwMTAyMDMwNDA1MDYwNzA4MDkwYTBiMGMwZDBlMGY6Nw=="),
        (12, "MDAwMTAyMDMwNDA1MDYwNzA4MDkwYTBiMGMwZDBlMGY6MTI="),
        (0, "MDAwMTAyMDMwNDA1MDYwNzA4MDkwYTBiMGMwZDBlMGY6MA=="),
        (
            u64::MAX,
            "MDAwMTAyMDMwNDA1MDYwNzA4MDkwYTBiMGMwZDBlMGY6MTg0NDY3NDQwNzM3MDk1NTE2MTU=",
        ),
    ] {
        let escape = focus_request_escape(&token(), PaneId::new(pane));
        assert_eq!(
            escape,
            format!("\u{1b}]1337;SetUserVar={FOCUS_USER_VAR}={encoded}\u{7}")
        );
        let inner = &escape[1..escape.len() - 1];
        assert!(
            inner.bytes().all(|byte| byte.is_ascii_graphic()),
            "{escape:?}"
        );
    }
    assert_eq!(format!("{:?}", token()), "FocusToken(..)");
}

/// The version line both doctor and Jump read: this build's is v6, the earlier generations v4 and v5 read 4 and 5,
/// and anything that is not exactly the marker plus decimal digits names no version. **A focus request is sent only
/// to a module from v6 on, and only with the token that module carries**: an older handler acts on a request any
/// printed bytes could carry.
#[test]
fn a19_the_version_line_is_read_one_way_and_only_v6_carries_a_token() {
    assert_eq!(MODULE_VERSION, 6);
    assert_eq!(FOCUS_REQUEST_SINCE, 6);
    assert_eq!(
        MODULE_VERSION_LINE,
        format!("{MODULE_MARKER}{MODULE_VERSION}")
    );
    assert_eq!(
        module_version(installed_module().as_bytes()),
        Some(MODULE_VERSION)
    );
    for (version, template) in [(4, V4_TEMPLATE), (5, V5_TEMPLATE)] {
        assert_eq!(
            module_version(old_module(template).as_bytes()),
            Some(version)
        );
        assert_eq!(module_focus_token(old_module(template).as_bytes()), None);
    }
    for unversioned in [
        "",
        "foreign\n",
        "-- agentlemancer bridge vold\n",
        "-- agentlemancer bridge v\n",
        "-- agentlemancer bridge v2x\n",
        "-- agentlemancer bridge v2 \n",
        " -- agentlemancer bridge v2\n",
        "-- agentlemancer bridge v3 \n",
        "-- agentlemancer bridge v99999999999999999999\n",
    ] {
        assert_eq!(
            module_version(unversioned.as_bytes()),
            None,
            "{unversioned:?}"
        );
    }

    // The token is read from a v6 module only, and only when it is well-formed.
    assert_eq!(
        module_focus_token(installed_module().as_bytes()),
        Some(token())
    );
    assert!(is_current_module(installed_module().as_bytes()));
    let token_line = format!("local AGENTLEMANCER_FOCUS_TOKEN = '{}'", token().as_str());
    for tokenless in [
        MODULE_TEMPLATE.to_owned(),
        installed_module().replace(&token_line, ""),
        installed_module().replace(
            token().as_str(),
            &token().as_str().to_ascii_uppercase().replace('0', "A"),
        ),
        installed_module().replace(token().as_str(), &token().as_str()[1..]),
        installed_module().replace(MODULE_VERSION_LINE, "-- agentlemancer bridge v5"),
    ] {
        assert_eq!(module_focus_token(tokenless.as_bytes()), None);
        assert!(!is_current_module(tokenless.as_bytes()));
    }
    assert!(!is_current_module(
        format!("{}-- hand edit\n", installed_module()).as_bytes()
    ));

    let root = TempDir::new().expect("temp dir");
    let bridge = integration(&root);
    assert_eq!(installed_focus_token(&bridge.module_path()), None);
    std::fs::create_dir_all(module_dir(&root)).expect("parent");
    std::fs::write(module_path(&root), old_module(V5_TEMPLATE)).expect("v5");
    assert_eq!(installed_focus_token(&bridge.module_path()), None);
    std::fs::write(module_path(&root), installed_module()).expect("v6");
    assert_eq!(installed_focus_token(&bridge.module_path()), Some(token()));
}

/// An installed v4 or v5 is agentlemancer's own and is upgraded in place by the ordinary install: one write whose
/// `before` is the old bytes exactly, applied atomically at the module path — after which the module is this build's
/// with a fresh token, the directory holds only that one file, and a second plan has nothing to do. This protects the
/// next version bump.
#[test]
fn a16_an_installed_v4_or_v5_is_upgraded_in_place() {
    for (old_version, template) in [(4, V4_TEMPLATE), (5, V5_TEMPLATE)] {
        let root = TempDir::new().expect("temp dir");
        let bridge = integration(&root);
        let old = old_module(template);
        let line = format!("{MODULE_MARKER}{old_version}");
        assert_eq!(old.lines().next(), Some(line.as_str()));
        let path = module_path(&root);
        std::fs::create_dir_all(module_dir(&root)).expect("parent");
        std::fs::write(&path, &old).expect("installed old module");

        let plan = bridge
            .plan_install(&mut entropy())
            .expect("an old module is ours");
        assert_eq!(plan.writes.len(), 1);
        assert_eq!(plan.writes[0].path, path);
        assert_eq!(plan.writes[0].before.as_deref(), Some(old.as_str()));
        assert_eq!(plan.writes[0].after, installed_module());
        bridge.apply(&plan).expect("upgrade");
        assert_eq!(
            std::fs::read(&path)
                .ok()
                .as_deref()
                .and_then(module_version),
            Some(MODULE_VERSION)
        );
        assert_eq!(installed_focus_token(&path), Some(token()));
        assert_eq!(
            dir_entries(&module_dir(&root)),
            vec![OsString::from(MODULE_FILE_NAME)],
            "v{old_version} is replaced where it was, nothing written beside it"
        );
        assert!(
            bridge
                .plan_install(&mut Broken)
                .expect("second plan")
                .is_already_installed()
        );
    }
}
