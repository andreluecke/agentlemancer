# ADR-0058: Spell keys, Glyphs and the dynamic key map — the UI and gesture record of Spells

**Status**: Accepted; amended 2026-11-13. The decision below covers digits, the Glyph slot, the Spellbook's row
grammar, the dynamic `?` help and the footer's glyph; the amendment adds the immersive footer bar, its arming and
its fade.
**Date**: 2026-11-12 (Arc 22, slice 3)
**Amends**: ADR-0023 (a Spell file may be cast by its digit; executables stay `S`-only), ADR-0024 (the Spell catalog's
refresh is a thread, never the tick's work), ADR-0057 (by its own dated amendment: `key`, `glyph`, F66–F68).

**Authority**: rulings G15–G19, G21, G22; the operator's answers Q13, Q15, Q30, Q32, Q36–Q42 and
`words_delegation`.

> 2026-12-03, moved from CONTEXT.md: the Spellbook never calls an unchecked Spell file castable: it is listed
> `[checked at cast]`, and every cast re-reads the Spell catalog. This record's body is left as written.

## Context

Slice 1 and 2 cast a Spell file from the Spellbook only. The operator casts the same few procedures many times a
day (G15: "explicit per Spell"), wants to recognise them by a mark of their own — emoji included (G17) — and wants the
key map to say which digit does what (Q37). A terminal and ratatui disagree about the width of some emoji (M8: raw ❄️
is two cells to ratatui and one to WezTerm's GUI), so a mark drawn naively shifts a row or leaves a stale cell.

## Decision

**Digits.** An unmodified `1`–`9` (SHIFT tolerated, as for every character key) casts the Spell file whose `key`
claims it — on the main screen and in the Spellbook's list, nowhere else: every text field (the Finder's query,
Rename, the worktree name, the forced-deletion name, a Spell's answer, the executable header's field) keeps the digit
as text, and the title screen, every other overlay, the sweep and the prune keep their own handling. `0` and a
digit with ctrl/alt/super/hyper/meta cast nothing and say so. A digit while a Spell holds the one-at-a-time slot is
refused naming that Spell (G19). The dispatch is local to the two handlers — never a handler in front of a field.

**Every press re-reads.** A digit (and `enter` on a Spell file's row) scans the spells folder once, off the UI
thread, and resolves the key on that scan: one claimant is cast from the very bytes the scan read (its definition
and its witness), so an edit casts at once; a key claimed by two files refuses both; an unclaimed key says so; a file
that claimed it and no longer parses is refused with its file and line, attributed through a `BindingMemory` of the last
digit→file binding any installed catalog showed (kept while the file stays unreadable in the folder, so a repeated
press, or a corruption a refresh saw first, still names it). A claimant is its raw entry (`SpellId`): a symlink alias of
a Spell file claims its key twice with it; no reader compares canonical paths. S1's definition gate guards the answers
and, when the cast file claims a key, the answered worker re-scans the folder and refuses with the claim's words before
any effect if a competing claim appeared meanwhile. A main-screen digit opens the Spellbook only when an Input must be
asked. A listing that fails is an observation, not an absence: the scan carries S1's unreadable-folder refusal, a press
answers it (never "no Spell has key"), the binding memory ignores the failed observation and keeps its records (an
observed deletion, a successful listing without the file, is what forgets one), and the answered worker refuses before any effect when it cannot
list the folder to exclude a competing claim. `gent spell check <file>` follows the same rule: a file that claims a key, checked
while the folder cannot be listed, prints the folder form's refusal line and exits 1 — never a clean result against an unobserved
catalog (an absent folder, and a file with no key, stay clean).

**The Spell catalog.** The Spellbook rows and the key map draw the last scan, which a thread
(`agentlemancer-spell-catalog`) refreshes at start, on opening `S` or `?`, every 2 000 ms while either is open, and
on every initiation — newer generations only. `S` no longer lists the folder, nor reads the selected Card's repository on the
UI thread: the repository is asked by one owned thread (`agentlemancer-spell-repo`) at a time — a reopening is held back and
coalesced, never started beside a live ask — and answered by wake; an executable's `enter` is held back with a flash until it
is known. Every Spellbook opening that can reach an executable asks (`S`, and a digit that opens it to ask an Input), and the
cockpit cancels and joins the ask before it exits: no probe child outlives it.

**The Glyph slot.** A `glyph` is one drawable grapheme of one or two cells once U+FE0E/U+FE0F are removed
(`agentlemancer_ui::judge_glyph`: segmentation by `unicode-segmentation` 1.13.3, width by ratatui's); ZWJ sequences,
flags, skin tones, controls, whitespace, zero-width and wider graphemes are refused by code point and measure, and the
Spell is drawn with ✧ U+2727 instead (still castable; `check` exits 1). It is drawn in a fixed two-cell slot: a
one-cell glyph is followed by a written space, never a skipped cell, and no width helper measures it. The ASCII tier
draws the digit plus a space (`*` plus a space unkeyed); in that tier the Spell surfaces S3 draws (rows, Spell help
entries, the footer's Spell line) are 7-bit: `·` and `—` are drawn `-` and `…` `...` by one function over a whole
sentence (the tier promises no more for a name or foreign text). Executables have no key and no glyph.

**The Spellbook row.** Summon, then the keyed Spell files in digit order, then the rest in raw filename byte order;
each row a marker, the digit, the slot, the inert name (the file name added when two names collide) and one
annotation (inputs, a refused glyph, a fatal problem, a claim made twice).

**The key map.** `?` draws the ordinary keys, a `0-9` row, then a `NUMBER KEYS` section with each bound digit, its
glyph and its name, refused digits noted — painted and scrolled from one owned list built per frame from the catalog.

**The footer.** A Spell file's footer line after its check carries its slot before S1's words; the outcome shows its
full form where `3 + its cells` fit the width (a finished `Build`: 42 columns, plain 43), the compact form otherwise; the ASCII tier draws the same cells with `-` for its separators.

## Rejected alternatives

- **An emoji whitelist** — Q41 refuses one; the rule is structural.
- **Measuring a glyph wherever it is drawn** — the per-`char` helpers disagree with whole-string width (M8); the
  slot is measured once, at the judge.
- **Implicit keys** (the first nine Spells) — Q40: no implicit assignment.
- **Answering an unbound digit from the drawn list** — the list may be stale; G21 wants the press to read.
- **A catalog refresh on the tick** — ADR-0024: no I/O on the tick.

## Consequences

The Spell key and Glyph join the one-way door of ADR-0057 (field values and their rules). One reviewed dependency
pin (`unicode-segmentation = "=1.13.3"`, no new package). No config key, CLI flag, persisted shape, data-dir file or
theme role. C3 (the desk's GUI capture) proves actual cells; a ratatui buffer cannot.

## Amendment (2026-11-13, Arc 22 slice 4) — the Spell bar

**Status**: Accepted.

- **Where.** In the immersive presentation only, from 80 columns, the footer's right part holds the **Spell bar**: from
  80 to 124 columns the **compact bar** on the footer's last row (the keycap row), one three-cell **Bar slot** per digit
  — the digit and its Glyph slot, `1🔥 2❄  3⎈ ` — one cell apart; from 125 the **hotbar** on the footer's last two rows,
  one slot 8 cells wide (10 from 187) and two rows tall — ` 1 🔥` above, the name cut to the slot by a grapheme-safe cut
  below — one blank column apart. The bar is right-aligned with a one-cell right margin and a two-cell gap to the left
  column, which keeps at least ⌈W/2⌉ cells and holds today's clauses, the Spell status line, a tip and the keycap line,
  wrapped at its own width; with a bar the keycap line is the footer's last left row and a tip sits above it (while a
  Spell is armed the armed block may take the keycap line's and the tip's rows, never a remedy, input or run clause). No bar
  below 80 columns, in plain, under an overlay, with no Spell file claiming a key, or when the frame would keep fewer than
  five content rows; then the footer is the one before this amendment, byte for byte.
- **Slots.** One per digit some Spell file claims, in digit order: castable; **claimed twice** (`{k}! `, hotbar `twice`);
  **broken** (`{k}! `, hotbar `broken`). Never rebound. Unkeyed and executable Spells stay in `S`. What does not fit is
  counted in **`+N`**; a click on it is `S`. ASCII tier: a castable slot is `[k]`.
- **Hits.** The paint and the click read one geometry (`FrameLayout::spell_bar`): a slot's zone is its whole rectangle;
  gaps, margins and the left column hit nothing a Spell owns.
- **Spell arming.** A first left click on a slot arms it (memory only; never a Card's or worktree's arming, never their
  Cast, Jump or touch target). The armed Spell's identity is its slot as drawn **and the content revision of every file
  behind it** (`SpellRevision`, a hash of the scanned bytes), so an edit of a command, a prompt, a layout or an Input's
  choices — or of a broken file that keeps its finding count — clears it, while an unchanged folder keeps it. The footer
  names its Steps and how to cast: `armed {slot} {name} · {steps} · click again or press {k} to cast`, word-wrapped
  within the rows the frame can grant; failing that the name (cut by whole graphemes) on one row and `{n} steps · click
  again or press {k} to cast` on the next; on one row `armed {slot} {n} steps · click again or press {k}` — the cast
  instruction is never cut and the Step description is the kinds or their count. A second left click on the armed slot
  is exactly its digit (`CastKey`): the same fresh read, refusals, field, picker and coordinator. `esc`, a right click,
  a click elsewhere or any other key disarms; no timer. Hidden, changed, an overlay, a focus loss, a resize or a run
  starting clears it. Arming never makes the footer taller than the frame allows, so it cannot hide the bar. A slot is
  drawn in one state at a time: a click that arms clears any live or pending Bar fade (the same slot, another, or one not
  yet stamped) and the armed cap stays constant, an accepted cast clears an arming before its fade starts, and a disarm
  leaves the idle slot at once with no remainder and no replay; a gesture that disarms nothing leaves a fade alone.
- **The Bar fade.** When a keyed Spell's execution is **accepted** — the coordinator's commit of history at the first
  attempted effect (S1's D18), not the `step 1/…` footer, which precedes every pre-effect refusal — its drawn slot
  flashes and fades over 1500 ms (ADR-0054's note of this date). A refusal at any point before the effect gets only its
  diagnostic. A cast answered in the Spellbook's field is accepted under the overlay, which hides the bar: no fade.
- **Roles.** Existing roles only: idle `text.dim`/`text.inverse` (key cell bold in colour), **armed `role.match`/`text.inverse`,
  bold**, **fade from `role.confirm`/`text.inverse`, bold, blending to the idle pair over the 1500 ms** (`role.confirm` is the
  theme files' alias of `state.idle`), disabled `text.dim` with `!` in `role.alert`, `+N` `text.dim`. This is the operator's
  C5 pre-check pick (2026-11-13, "Set A", from real `wezterm-gui` swatches under niri): `role.facet` as the armed fill is the
  same lilac as the idle fill in Séance (1.33 : 1) and a fade from `state.busy` is the Working state's colour, close to
  amber in Votive; the armed fill reads 14.51 / 14.51 / 13.86 against `text.inverse` and 2.08–2.19 against the idle fill,
  and the fade's text stays at least 6.8 : 1 throughout (Cold Crypt / Séance / Votive). `role.facet` and `text.selected`
  remain the armed alternatives, `state.busy` and `role.match` the fade's; the C5 gate on the built cockpit confirms the
  pick and the pick lives in one table (`BAR_ROLES`). **`NO_COLOR`**: an armed slot is the Card's armed mark of the glyph
  table (`➤`, ASCII `&`) in the slot's first cell — the digit in the compact bar, the leading blank of the top row in the
  hotbar — plus bold, with animation on or off; a fade is bold only, for the 1500 ms, with the one colourless deadline at
  its end; no reverse video (the UI draws it nowhere), and armed and fading never coexist. No new role, config key or
  theme field.
