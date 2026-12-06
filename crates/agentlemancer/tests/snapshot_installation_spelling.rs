//! Source-level acceptance net for Arc 10's one snapshot installation spelling.

use std::fs;
use std::path::{Path, PathBuf};

fn strip_comments_and_literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"//") {
            while index < bytes.len() && bytes[index] != b'\n' {
                output.push(' ');
                index += 1;
            }
        } else if bytes[index..].starts_with(b"/*") {
            output.push_str("  ");
            index += 2;
            let mut depth = 1_u32;
            while index < bytes.len() && depth > 0 {
                if bytes[index..].starts_with(b"/*") {
                    depth += 1;
                    output.push_str("  ");
                    index += 2;
                } else if bytes[index..].starts_with(b"*/") {
                    depth -= 1;
                    output.push_str("  ");
                    index += 2;
                } else {
                    output.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                    index += 1;
                }
            }
            assert_eq!(depth, 0, "unterminated block comment");
        } else if bytes[index] == b'"' {
            output.push(' ');
            index += 1;
            let mut escaped = false;
            while index < bytes.len() {
                let byte = bytes[index];
                output.push(if byte == b'\n' { '\n' } else { ' ' });
                index += 1;
                if byte == b'"' && !escaped {
                    break;
                }
                escaped = byte == b'\\' && !escaped;
                if byte != b'\\' {
                    escaped = false;
                }
            }
        } else if bytes[index] == b'\''
            && ((index + 2 < bytes.len() && bytes[index + 2] == b'\'')
                || (index + 3 < bytes.len()
                    && bytes[index + 1] == b'\\'
                    && bytes[index + 3] == b'\''))
        {
            let end = if bytes[index + 1] == b'\\' {
                index + 4
            } else {
                index + 3
            };
            output.extend(std::iter::repeat_n(' ', end - index));
            index = end;
        } else if bytes[index] == b'r'
            && index + 1 < bytes.len()
            && (bytes[index + 1] == b'"' || bytes[index + 1] == b'#')
        {
            let hashes = bytes[index + 1..]
                .iter()
                .take_while(|byte| **byte == b'#')
                .count();
            let quote = index + 1 + hashes;
            if quote < bytes.len() && bytes[quote] == b'"' {
                output.extend(std::iter::repeat_n(' ', 2 + hashes));
                index = quote + 1;
                loop {
                    assert!(index < bytes.len(), "unterminated raw string");
                    let closes = bytes[index] == b'"'
                        && bytes.get(index + 1..index + 1 + hashes) == Some(&vec![b'#'; hashes]);
                    output.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                    index += 1;
                    if closes {
                        output.extend(std::iter::repeat_n(' ', hashes));
                        index += hashes;
                        break;
                    }
                }
            } else {
                output.push('r');
                index += 1;
            }
        } else {
            output.push(char::from(bytes[index]));
            index += 1;
        }
    }
    output
}

fn without_cfg_test_items(source: &str) -> Result<String, String> {
    const ATTRIBUTE: &str = "#[cfg(test)]";
    let mut output = String::with_capacity(source.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(relative) = source[search..].find(ATTRIBUTE) {
        let start = search + relative;
        output.push_str(&source[copied..start]);
        let mut cursor = start + ATTRIBUTE.len();
        let bytes = source.as_bytes();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        while bytes.get(cursor..cursor + 2) == Some(b"#[") {
            let close = source[cursor + 2..]
                .find(']')
                .map(|offset| cursor + 2 + offset + 1)
                .ok_or_else(|| "unterminated attribute after #[cfg(test)]".to_owned())?;
            cursor = close;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
        }

        let mut parens = 0_u32;
        let mut brackets = 0_u32;
        let mut item_end = None;
        for (offset, byte) in bytes[cursor..].iter().enumerate() {
            let at = cursor + offset;
            match byte {
                b'(' => parens += 1,
                b')' => {
                    parens = parens
                        .checked_sub(1)
                        .ok_or_else(|| "unbalanced cfg(test) item parentheses".to_owned())?;
                }
                b'[' => brackets += 1,
                b']' => {
                    brackets = brackets
                        .checked_sub(1)
                        .ok_or_else(|| "unbalanced cfg(test) item brackets".to_owned())?;
                }
                b';' if parens == 0 && brackets == 0 => {
                    item_end = Some(at + 1);
                    break;
                }
                b'{' if parens == 0 && brackets == 0 => {
                    let mut depth = 1_u32;
                    for (body_offset, body_byte) in bytes[at + 1..].iter().enumerate() {
                        match body_byte {
                            b'{' => depth += 1,
                            b'}' => {
                                depth = depth
                                    .checked_sub(1)
                                    .ok_or_else(|| "unbalanced cfg(test) item body".to_owned())?;
                                if depth == 0 {
                                    let mut end = at + 2 + body_offset;
                                    if bytes.get(end) == Some(&b';') {
                                        end += 1;
                                    }
                                    item_end = Some(end);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    break;
                }
                b',' if parens == 0 && brackets == 0 => {
                    return Err("unsupported comma-terminated #[cfg(test)] shape".to_owned());
                }
                _ => {}
            }
        }
        let end = item_end.ok_or_else(|| "unterminated #[cfg(test)] item".to_owned())?;
        output.extend(std::iter::repeat_n(' ', source[start..end].chars().count()));
        copied = end;
        search = end;
    }
    output.push_str(&source[copied..]);
    Ok(output)
}

fn count(source: &str, needle: &str) -> usize {
    source.match_indices(needle).count()
}

fn function_body<'a>(source: &'a str, signature: &str) -> Result<&'a str, String> {
    let start = source
        .find(signature)
        .ok_or_else(|| format!("missing function `{signature}`"))?;
    let open = source[start..]
        .find('{')
        .map(|offset| start + offset)
        .ok_or_else(|| format!("missing body for `{signature}`"))?;
    let mut depth = 0_u32;
    for (offset, byte) in source.as_bytes()[open..].iter().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| format!("unbalanced body for `{signature}`"))?;
                if depth == 0 {
                    return Ok(&source[open + 1..open + offset]);
                }
            }
            _ => {}
        }
    }
    Err(format!("unterminated body for `{signature}`"))
}

fn require_count(source: &str, needle: &str, expected: usize, owner: &str) -> Result<(), String> {
    let actual = count(source, needle);
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "expected {expected} `{needle}` in {owner}, found {actual}"
        ))
    }
}

fn check(source: &str) -> Result<(), String> {
    let source = without_cfg_test_items(&strip_comments_and_literals(source))?;
    require_count(&source, "fn install_snapshot(", 1, "production source")?;
    require_count(&source, "self.install_snapshot(", 2, "production source")?;
    require_count(&source, ".replace_raised(", 1, "production source")?;

    let worker = function_body(&source, "fn install_async_gather(")?;
    let inline = function_body(&source, "fn pass(")?;
    let installer = function_body(&source, "fn install_snapshot(")?;
    let inline_finder = function_body(&source, "fn enrich_finder(")?;
    require_count(worker, "self.install_snapshot(", 1, "install_async_gather")?;
    require_count(inline, "self.install_snapshot(", 1, "pass")?;
    require_count(installer, ".replace_raised(", 1, "install_snapshot")?;
    require_count(installer, ".record(", 1, "install_snapshot worker guard")?;
    require_count(inline_finder, ".record(", 1, "enrich_finder")?;
    for forbidden in [
        ".forget(",
        "raised_folder_facts(",
        "Enrichment::new(",
        "enrichment = Enrichment",
        "mem::take(&mut self.catalog.enrichment",
        "mem::replace(&mut self.catalog.enrichment",
        "replace_raised_elsewhere(",
    ] {
        if source.contains(forbidden) {
            return Err(format!("forbidden installation spelling `{forbidden}`"));
        }
    }
    // No crate-wide `.record(` count: the two functions above are where the installation's facts
    // land, and an unrelated `.record(` anywhere else is not this net's business.
    Ok(())
}

/// Whether `path` is compiled into the shipped binary's installation path: test-only files and
/// the feature-gated e2e probe (`src/run/e2e_probe.rs`, off in every shipped binary) are not.
fn is_production(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let in_run = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|parent| parent == "run");
    !(name.ends_with("_tests.rs") || in_run && (name.contains("tests") || name == "e2e_probe.rs"))
}

fn production_sources() -> String {
    fn visit(directory: &Path, paths: &mut Vec<PathBuf>) {
        let entries = fs::read_dir(directory)
            .unwrap_or_else(|error| panic!("{} must be readable: {error}", directory.display()));
        for entry in entries {
            let entry =
                entry.unwrap_or_else(|error| panic!("source entry must be readable: {error}"));
            let path = entry.path();
            if path.is_dir() {
                visit(&path, paths);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && is_production(&path)
            {
                paths.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut paths = Vec::new();
    visit(&root, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{} must be readable: {error}", path.display()))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `source` with `from` replaced by `to` once; a `from` the source no longer spells fails here,
/// so a reformat can never turn a mutation into a silent no-op.
fn replace_once(source: &str, from: &str, to: &str) -> String {
    assert_eq!(
        count(source, from),
        1,
        "the mutation anchor must appear exactly once in the production source: {from}"
    );
    source.replacen(from, to, 1)
}

/// `source` with `statement` as the first statement of the body of the function `signature`
/// opens — where a regression of the installation would actually be written.
fn inject_into(source: &str, signature: &str, statement: &str) -> String {
    assert_eq!(
        count(source, signature),
        1,
        "the injection anchor must appear exactly once in the production source: {signature}"
    );
    let start = source.find(signature).unwrap_or_default();
    let open = source[start..].find('{').map_or_else(
        || panic!("`{signature}` must have a body"),
        |offset| start + offset + 1,
    );
    format!("{}\n{statement}\n{}", &source[..open], &source[open..])
}

#[test]
fn installation_spelling_has_two_real_delegations_and_one_atomic_replacement() {
    check(&production_sources()).unwrap_or_else(|error| panic!("{error}"));
}

#[test]
fn installation_spelling_rejects_duplicate_raw_delegated_and_reset_protocols() {
    let source = production_sources();
    for mutation in [
        ".replace_raised(&self.derived.cards, &snapshot.repos);",
        ".forget(&card.folder);",
        ".record(card.folder.clone(), facts);",
        "for card in &self.derived.cards { self.catalog.enrichment.forget(&card.folder); }\nfor (folder, facts) in answers { self.catalog.enrichment.record(folder, facts); }",
        "for (folder, facts) in answers { self.catalog.enrichment.record(folder, facts); }\nfor card in &self.derived.cards { self.catalog.enrichment.forget(&card.folder); }",
        "raised_folder_facts(&self.derived.cards, &snapshot.repos);",
        "replace_raised_elsewhere();",
        "delegate.replace_raised(&self.derived.cards, &snapshot.repos);",
        "delegate.record(folder, facts);",
        "let _ = Enrichment::new();",
        "mem::take(&mut self.catalog.enrichment);",
        "mem::replace(&mut self.catalog.enrichment, Default::default());",
    ] {
        let mutated = inject_into(&source, "fn install_snapshot(", mutation);
        assert!(
            check(&mutated).is_err(),
            "mutation escaped the net: {mutation}"
        );
    }

    let moved_delegation = replace_once(
        &replace_once(
            &source,
            "self.install_snapshot(snapshot, InstallationMode::Inline { portal_before });",
            "let _ = snapshot; let _ = portal_before;",
        ),
        "fn rotate_events(&mut self)",
        "fn unrelated(&mut self, snapshot: TickSnapshot, portal_before: Option<PaneId>) { self.install_snapshot(snapshot, InstallationMode::Inline { portal_before }); }\nfn rotate_events(&mut self)",
    );
    assert!(
        check(&moved_delegation).is_err(),
        "moving pass's delegation to an unrelated method must fail"
    );

    let delegated_file = format!(
        "{source}\nfn delegated_protocol(enrichment: &mut Enrichment, card: &Card, facts: FolderFacts) {{ enrichment.forget(&card.folder); enrichment.record(card.folder.clone(), facts); }}"
    );
    assert!(
        check(&delegated_file).is_err(),
        "a raw protocol delegated to any production source file must fail"
    );

    let harmless = format!(
        "// .forget( and .replace_raised(\nconst _: &str = r#\"raised_folder_facts(\"#;\n#[cfg(test)] fn fixture() {{ enrichment.forget(folder); }}\n#[cfg(test)] mod fixture_strings {{ const RAW: &str = \".record(\"; }}\nfn production_after_tests() {{ let brace = '{{'; let _ = brace; }}\n{source}"
    );
    check(&harmless)
        .unwrap_or_else(|error| panic!("comments and strings must be ignored: {error}"));

    assert!(
        without_cfg_test_items("#[cfg(test)] value, fn production() {}").is_err(),
        "unsupported cfg(test) shapes fail closed"
    );
}
