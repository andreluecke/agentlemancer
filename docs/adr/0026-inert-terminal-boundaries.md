# ADR-0026: Inert terminal boundaries

**Status**: Accepted
**Date**: 2026-09-11

## Decision

agentlemancer encodes another program's terminal-facing control and bidi-format characters as visible,
inert placeholders rather than dropping them (R1). `agentlemancer-core::domain::InertText` replaces raw
presentation values and follows the `SpellFolder` shape: `from_untrusted`, then `as_str` (R2).
`WorktreeBadge` stores `InertText` for both fields, minted by `agentlemancer-system::repo_probe`; folder
fallbacks and pane descriptions mint where foreign text is still distinguishable from
agentlemancer-authored prose.

There is one character classifier and two policies over it. The value policy encodes
`!is_title_text(ch) && ch != '\t'`: tab remains literal, while a foreign newline is encoded because
one value cannot author line structure. The wrapping writer applies the writer policy, which also
exempts `\n`; the LF emitted by `writeln!` is agentlemancer-authored layout (R5). Both policies consume
`is_title_text`, so the active character set has one definition.

The wrapping writer type is the terminal enforcement point (R3). The binary obtains stdout and
stderr through that type. A source-boundary test scans `crates/agentlemancer/src` for ordinary
`io::stdout()`/`io::stderr()` constructions and direct print macros outside the wrapper module. The
detector is a spelling-based net against accidental sinks, not a wall: an aliased import can evade
it, and its fixture test records that known negative. A detected spelling fails the test stage;
clippy is not configured to enforce this boundary.

The Integration preview is an honest projection, not a reversible encoding. When bytes are
encoded, it reports their UTF-8 byte count and says the preview is not the file's bytes (R4).

## Roadmap Corrections

The roadmap framed F-1 as five scrubbers failing to share one policy. Source inspection showed all
five delegate to the central classifier, as do the other production delegates. The defect is the
terminal sinks that called no policy, and visible encoding correctly adds a second policy rather
than reusing a title scrubber that deletes evidence.

The original F-9 scope treated sidebar rendering as already safe. It was not: `describe_pane`
presented an observed cwd and process-derived command without applying `is_title_text`. Those two
values join `WorktreeBadge` and `display_title` folder fallbacks in this decision's presentation
boundary.

## Consequences

The Finder scores and attributes on the same encoded badge text the user sees, and never on a raw
value it does not. **It does not filter on the branch, and this decision did not change that**: the
free-text filter's haystacks remain the four `CatalogView::matches` has always promised — native
title, alias, folder, placeholder — while the branch weights and explains rows that already
survived. Making the branch searchable would be a user-visible change to Finder behaviour and is a
separate decision. The raw badge value is not retained beside its presentation value, and
`WorktreeBadge` remains non-serialized and absent from `agentlemancer-store`.

The writer policy must preserve authored newlines, so one-line diagnostics must mint each foreign
interpolation with the value policy before prose and value become one buffer. Formatting that
already escapes its input, such as `Debug` for the CLI argv echo, is not encoded twice.
