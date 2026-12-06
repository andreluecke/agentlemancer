#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use super::*;

fn collect(
    cursor: &mut JsonlCursor,
    path: &Path,
    budget: u64,
) -> Result<(StepReport, Vec<String>), SourceError> {
    let mut seen = Vec::new();
    let report = cursor.step(&RealFs, path, budget, &mut |event| match event {
        LineEvent::Reset => seen.push("reset".to_owned()),
        LineEvent::Line { number, bytes } => {
            seen.push(format!("{number}:{}", String::from_utf8_lossy(bytes)));
        }
        LineEvent::Overlong { number } => seen.push(format!("{number}:overlong")),
    })?;
    Ok((report, seen))
}

fn file(content: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.jsonl");
    fs::write(&path, content).unwrap();
    (dir, path)
}

#[test]
fn fnv1a_matches_the_published_test_vectors() {
    assert_eq!(fnv1a(FNV_OFFSET, b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a(FNV_OFFSET, b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a(FNV_OFFSET, b"foobar"), 0x8594_4171_f739_67e8);
    assert_eq!(
        fnv1a(fnv1a(FNV_OFFSET, b"foo"), b"bar"),
        fnv1a(FNV_OFFSET, b"foobar"),
        "chunking is not visible in the hash"
    );
}

#[test]
fn a_cold_read_hands_each_complete_line_once_and_keeps_the_partial_suffix() {
    let (_dir, path) = file(b"one\ntwo\nthr");
    let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(seen, ["reset", "1:one", "2:two"]);
    assert_eq!(report.continuity, Continuity::Fresh);
    assert_eq!(report.cost.content_bytes, 11);
    assert_eq!(report.cost.verification_bytes, 0);
    assert!(report.done);
    assert_eq!(
        (cursor.offset(), cursor.lines(), cursor.read_to()),
        (8, 2, 11)
    );
    // The newline completes the line, split anywhere.
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"ee\n")
        .unwrap();
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(seen, ["3:three"]);
    assert_eq!(report.continuity, Continuity::Appended);
    assert_eq!(
        report.cost.verification_bytes, 11,
        "the prefix is proved whole"
    );
    assert_eq!(report.cost.content_bytes, 3);
}

#[test]
fn a_chunked_build_reads_every_byte_once_and_never_verifies() {
    let (_dir, path) = file(b"alpha\nbeta\ngamma\n");
    let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
    let (mut content, mut verification, mut lines) = (0, 0, Vec::new());
    loop {
        let (report, seen) = collect(&mut cursor, &path, 4).unwrap();
        assert!(report.cost.content_bytes <= 4);
        content += report.cost.content_bytes;
        verification += report.cost.verification_bytes;
        lines.extend(seen);
        if report.done {
            break;
        }
    }
    assert_eq!((content, verification), (17, 0));
    assert_eq!(lines, ["reset", "1:alpha", "2:beta", "3:gamma"]);
}

#[test]
fn a_chunked_verification_spends_its_budget_across_steps_and_then_reads_on() {
    let (_dir, path) = file(b"alpha\nbeta\n");
    let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
    collect(&mut cursor, &path, u64::MAX).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"gamma\n")
        .unwrap();
    let mut verification = 0;
    let mut steps = 0;
    let lines = loop {
        let (report, seen) = collect(&mut cursor, &path, 3).unwrap();
        steps += 1;
        verification += report.cost.verification_bytes;
        if report.done {
            break seen;
        }
        assert!(steps < 100);
    };
    assert_eq!(verification, 11);
    assert_eq!(lines.last().map(String::as_str), Some("3:gamma"));
    assert!(!lines.contains(&"reset".to_owned()));
}

#[test]
fn an_equal_size_rewrite_and_a_rewrite_plus_growth_rebuild() {
    let (_dir, path) = file(b"alpha\nbeta\n");
    let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
    collect(&mut cursor, &path, u64::MAX).unwrap();
    // Same inode, same length, one byte of the middle changed.
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all(b"alpha\nbeTa\n")
        .unwrap();
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
    assert_eq!(seen, ["reset", "1:alpha", "2:beTa"]);
    // An early byte rewritten, the last bytes untouched, a line appended: not an append.
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all(b"Alpha\nbeTa\nnew\n")
        .unwrap();
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
    assert_eq!(seen, ["reset", "1:Alpha", "2:beTa", "3:new"]);
}

#[test]
fn truncation_and_replacement_rebuild_from_zero() {
    let (dir, path) = file(b"alpha\nbeta\n");
    let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
    collect(&mut cursor, &path, u64::MAX).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(6)
        .unwrap();
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
    assert_eq!(seen, ["reset", "1:alpha"]);
    let staged = dir.path().join("staged");
    fs::write(&staged, b"alpha\nzzz\nyyy\n").unwrap();
    fs::rename(&staged, &path).unwrap();
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
    assert_eq!(seen, ["reset", "1:alpha", "2:zzz", "3:yyy"]);
}

#[test]
fn a_source_error_discards_the_cursor() {
    let (dir, path) = file(b"alpha\n");
    let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
    collect(&mut cursor, &path, u64::MAX).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(
        collect(&mut cursor, &path, u64::MAX).unwrap_err(),
        SourceError::Absent
    );
    assert_eq!(cursor.read_to(), 0);
    fs::create_dir(&path).unwrap();
    assert_eq!(
        collect(&mut cursor, &path, u64::MAX).unwrap_err(),
        SourceError::NotAFile
    );
    fs::remove_dir(&path).unwrap();
    fs::write(&path, b"alpha\n").unwrap();
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Fresh);
    assert_eq!(seen, ["reset", "1:alpha"]);
    drop(dir);
}

#[test]
fn only_a_missing_file_is_absent_and_only_transient_kinds_retry() {
    let missing = io::Error::from(io::ErrorKind::NotFound);
    assert_eq!(SourceError::from_io(&missing), SourceError::Absent);
    for (kind, retry) in [
        (io::ErrorKind::Interrupted, Retry::Retriable),
        (io::ErrorKind::WouldBlock, Retry::Retriable),
        (io::ErrorKind::TimedOut, Retry::Retriable),
        (io::ErrorKind::PermissionDenied, Retry::Terminal),
    ] {
        assert_eq!(
            SourceError::from_io(&io::Error::from(kind)),
            SourceError::Unreadable { kind, retry }
        );
    }
}

#[test]
fn bytes_split_on_newline_only_so_a_multibyte_character_may_straddle_chunks() {
    let text = "ü✓😀\n".as_bytes();
    let (_dir, path) = file(text);
    for budget in 1..=text.len() as u64 {
        let mut cursor = JsonlCursor::new(ContinuityProof::WholePrefix);
        let mut lines = Vec::new();
        loop {
            let (report, seen) = collect(&mut cursor, &path, budget).unwrap();
            lines.extend(seen);
            if report.done {
                break;
            }
        }
        assert_eq!(lines, ["reset", "1:ü✓😀"], "budget {budget}");
    }
}

// ---- a side file's identity and its budgeted slices (ADR-0049's slice-2 addendum) ---------------

#[test]
fn stat_regular_names_what_is_there_and_reads_no_byte() {
    let (dir, path) = file(b"0123456789");
    let meta = stat_regular(&RealFs, &path).unwrap();
    assert_eq!(meta.len, 10);
    assert!(meta.is_file);
    assert_eq!(
        stat_regular(&RealFs, &dir.path().join("absent")),
        Err(SourceError::Absent)
    );
    assert_eq!(
        stat_regular(&RealFs, dir.path()),
        Err(SourceError::NotAFile),
        "a directory is not a regular file"
    );
}

#[test]
fn read_chunk_returns_one_slice_and_never_past_the_identity_it_was_given() {
    let (_dir, path) = file(b"0123456789");
    let meta = stat_regular(&RealFs, &path).unwrap();
    assert_eq!(read_chunk(&RealFs, &path, &meta, 0, 4).unwrap(), b"0123");
    assert_eq!(read_chunk(&RealFs, &path, &meta, 4, 4).unwrap(), b"4567");
    assert_eq!(read_chunk(&RealFs, &path, &meta, 8, 4).unwrap(), b"89");
    assert_eq!(read_chunk(&RealFs, &path, &meta, 10, 4).unwrap(), b"");
    assert_eq!(read_chunk(&RealFs, &path, &meta, 99, 4).unwrap(), b"");
    assert_eq!(
        read_chunk(&RealFs, &path, &meta, 0, u64::MAX).unwrap(),
        b"0123456789",
        "a want past the length is the length"
    );
}

#[test]
fn read_chunk_fails_changed_when_the_file_moved_since_the_stat() {
    let (dir, path) = file(b"0123456789");
    let meta = stat_regular(&RealFs, &path).unwrap();
    fs::write(&path, b"0123456789ab").unwrap();
    assert_eq!(
        read_chunk(&RealFs, &path, &meta, 0, 4),
        Err(RegularReadError::Changed),
        "a different length"
    );
    let meta = stat_regular(&RealFs, &path).unwrap();
    let other = dir.path().join("other");
    fs::write(&other, b"abcdefghijkl").unwrap();
    fs::rename(&other, &path).unwrap();
    assert_eq!(
        read_chunk(&RealFs, &path, &meta, 0, 4),
        Err(RegularReadError::Changed),
        "another file of the same length"
    );
    assert_eq!(
        read_chunk(&RealFs, &dir.path().join("absent"), &meta, 0, 4),
        Err(RegularReadError::Source(SourceError::Absent))
    );
}

// ---- Rule Jb: the bounded continuity check ----

fn bounded() -> JsonlCursor {
    JsonlCursor::new(ContinuityProof::BoundedTail)
}

/// `n` lines of 99 bytes plus a newline: 100 bytes each.
fn lines_of_100(n: usize, tag: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..n {
        out.extend_from_slice(format!("{i:04}").as_bytes());
        out.extend(std::iter::repeat_n(tag, 95));
        out.push(b'\n');
    }
    out
}

fn overwrite(path: &Path, at: u64, bytes: &[u8]) {
    use std::os::unix::fs::FileExt as _;
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.write_all_at(bytes, at).unwrap();
}

fn append(path: &Path, bytes: &[u8]) {
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
}

#[test]
fn bounded_unchanged_verifies_exactly_the_window_then_reads_what_was_appended() {
    let content = lines_of_100(100, b'a'); // 10,000 bytes
    let (_dir, path) = file(&content);
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();

    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Unchanged);
    assert_eq!(report.cost.verification_bytes, BOUNDED_TAIL_BYTES);
    assert_eq!(report.cost.content_bytes, 0);
    assert!(seen.is_empty() && report.done);

    append(&path, b"new\n");
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Appended);
    assert_eq!(report.cost.verification_bytes, BOUNDED_TAIL_BYTES);
    assert_eq!(report.cost.content_bytes, 4);
    assert_eq!(seen, ["101:new"]);
}

#[test]
fn bounded_window_of_a_short_file_is_its_whole_consumed_prefix() {
    let (_dir, path) = file(b"alpha\nbeta\npart");
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();
    let (report, _) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Unchanged);
    // The partial suffix is consumed too, so it is part of the window.
    assert_eq!(report.cost.verification_bytes, 15);
    append(&path, b"ial\n");
    let (_, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(seen, ["3:partial"]);
}

#[test]
fn bounded_a_changed_tail_byte_rebuilds_even_at_equal_size() {
    let content = lines_of_100(100, b'a');
    let (_dir, path) = file(&content);
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();
    // The last byte before the newline of the last line.
    overwrite(&path, content.len() as u64 - 2, b"Z");
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
    assert_eq!(seen.first().map(String::as_str), Some("reset"));
    assert_eq!(seen.len(), 101);
    assert!(seen[100].ends_with('Z'));
    assert_eq!(report.cost.verification_bytes, BOUNDED_TAIL_BYTES);
}

#[test]
fn bounded_a_mid_file_rewrite_outside_the_window_is_not_seen() {
    // The accepted residual of a proved append-only harness (ADR-0050).
    let content = lines_of_100(100, b'a');
    let (_dir, path) = file(&content);
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();
    overwrite(&path, 150, b"Q");
    let (report, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Unchanged);
    assert_eq!(seen.len(), 0);
    // And the whole-prefix proof sees the same rewrite.
    let (_dir2, path2) = file(&content);
    let mut whole = JsonlCursor::new(ContinuityProof::WholePrefix);
    collect(&mut whole, &path2, u64::MAX).unwrap();
    overwrite(&path2, 150, b"Q");
    let (report, _) = collect(&mut whole, &path2, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
}

#[test]
fn bounded_truncation_replacement_and_regrowth_rebuild() {
    let content = lines_of_100(100, b'a');
    let (dir, path) = file(&content);
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();

    // Truncated below the consumed end.
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(5000)
        .unwrap();
    let (report, _) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);

    // Same inode, truncated and regrown past the old end with other bytes: the tail differs.
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(0)
        .unwrap();
    append(&path, &lines_of_100(120, b'b'));
    let (report, _) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);

    // A new inode with identical bytes.
    let bytes = fs::read(&path).unwrap();
    let replacement = dir.path().join("other.jsonl");
    fs::write(&replacement, &bytes).unwrap();
    fs::rename(&replacement, &path).unwrap();
    let (report, _) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(report.continuity, Continuity::Rebuild);
}

#[test]
fn bounded_a_budget_below_the_window_verifies_across_steps_before_reading_content() {
    let content = lines_of_100(100, b'a');
    let (_dir, path) = file(&content);
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();
    append(&path, b"tail\n");

    let (mut verification, mut content_bytes, mut steps) = (0, 0, 0);
    let mut seen_all = Vec::new();
    loop {
        let (report, seen) = collect(&mut cursor, &path, 1000).unwrap();
        steps += 1;
        if verification + report.cost.verification_bytes < BOUNDED_TAIL_BYTES {
            assert_eq!(
                report.cost.content_bytes, 0,
                "no content before the window is proved"
            );
            assert!(cursor.verifying());
        }
        verification += report.cost.verification_bytes;
        content_bytes += report.cost.content_bytes;
        seen_all.extend(seen);
        if report.done {
            break;
        }
        assert!(steps < 20);
    }
    assert_eq!((verification, content_bytes), (BOUNDED_TAIL_BYTES, 5));
    assert_eq!(seen_all, ["101:tail"]);
}

#[test]
fn bounded_a_tail_rewritten_while_the_window_is_being_proved_rebuilds() {
    let content = lines_of_100(100, b'a');
    let (_dir, path) = file(&content);
    let mut cursor = bounded();
    collect(&mut cursor, &path, u64::MAX).unwrap();
    let (first, _) = collect(&mut cursor, &path, 1000).unwrap();
    assert!(!first.done && cursor.verifying());
    overwrite(&path, content.len() as u64 - 3, b"ZZ");
    let mut rebuilt = false;
    for _ in 0..40 {
        let (report, _) = collect(&mut cursor, &path, 1000).unwrap();
        rebuilt |= report.continuity == Continuity::Rebuild;
        if report.done {
            break;
        }
    }
    assert!(rebuilt);
}

#[test]
fn bounded_keeps_only_the_last_window_across_pieces_larger_than_it() {
    // A build over several pieces keeps exactly the final 4096 consumed bytes.
    let content = lines_of_100(2000, b'a'); // 200,000 bytes, three pieces
    let (_dir, path) = file(&content);
    let mut cursor = bounded();
    for budget in [7_u64, 100_000, u64::MAX] {
        let (_d, p) = file(&content);
        let mut c = bounded();
        loop {
            let (report, _) = collect(&mut c, &p, budget).unwrap();
            if report.done {
                break;
            }
        }
        let (report, _) = collect(&mut c, &p, u64::MAX).unwrap();
        assert_eq!(report.continuity, Continuity::Unchanged, "budget {budget}");
        assert_eq!(
            report.cost.verification_bytes, BOUNDED_TAIL_BYTES,
            "budget {budget}"
        );
    }
    collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(cursor.proof(), ContinuityProof::BoundedTail);
}

/// C6 (ADR-0050's slice-2 addendum): omp 18.18's one rewrite of a live session file
/// (D4 O9: `"errorId":0` added to six earlier assistant lines, the header's `title` filled) shifts
/// every byte after the first rewritten line, so the bounded tail check detects it — the cursor
/// rebuilds instead of reading the new file as an append.
#[test]
fn the_bounded_tail_detects_d4s_rewrite_of_a_live_omp_file_and_rebuilds() {
    let d4 = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/omp-d4");
    let name = "2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b.jsonl";
    let before = fs::read(d4.join("steps/s04b-ask-timed").join(name)).unwrap();
    let after = fs::read(
        d4.join("sessions/--work-arc21-capture-scratch--")
            .join(name),
    )
    .unwrap();
    assert!(
        after.len() > before.len() + 4096,
        "the final file is the rewritten s04b bytes plus later records"
    );
    let (_dir, path) = file(&before);
    let mut cursor = JsonlCursor::new(ContinuityProof::BoundedTail);
    let (first, _) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(first.continuity, Continuity::Fresh);
    // The same inode, rewritten and grown: the proof compares the last 4 KiB the cursor consumed.
    fs::write(&path, &after).unwrap();
    let (second, seen) = collect(&mut cursor, &path, u64::MAX).unwrap();
    assert_eq!(second.continuity, Continuity::Rebuild, "never an append");
    assert_eq!(seen.first().map(String::as_str), Some("reset"));
}
