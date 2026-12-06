Feature: Event-file rotation
  ADR-0006: the reporter neither rotates nor throttles — it does exactly one O_APPEND write
  and exits 0 fast — so the sidebar rotates instead. A live event file over
  EVENT_FILE_MAX_BYTES is renamed, never copy-and-truncated, to a generation-numbered
  archive; delivery order becomes (generation, head_line, offset, line) — the generation, the
  line's omp spawn run (its head line and pid offset, ADR-0039), and the physical line; and
  this is a data-dir layout change,
  therefore a one-way door: the archive naming scheme is add-only, and its extension keeps it
  invisible to every agentlemancer that predates it.

  Scenario: An oversized live file is rotated to a generation-0 archive
    Given a Session's live event file is over the rotation cap
    When the next poll tick completes
    Then that file is renamed to a generation-0 archive
    And a fresh, empty live file is ready for the next hook event

  Scenario: A rename, never a copy-and-truncate
    # Rename is atomic and keeps the inode, so a hook appending at that instant lands in
    # exactly one of the two files and no line is ever lost.
    Given a Session's live event file is over the rotation cap
    When rotation and a concurrent hook append happen at effectively the same time
    Then every line lands in exactly one of the archive or the live file
    And no line is lost and no line is duplicated

  Scenario: An event's position is unchanged by the rotation that archives it
    # (generation, line) — the file generation and physical line an event was read from — is
    # identical before and after rotation; and because a spawn run is computed from the lines
    # before a line in its own file, never across a generation, (head_line, offset) is too. All
    # four components unchanged is what keeps the fold's duplicate absorption exact across a
    # rotation.
    Given an event was delivered from a Session's live file before it rotated
    When that file rotates and the same event is read again from the archive
    Then it is read from the same generation and physical line
    And it is delivered at the same (generation, head_line, offset, line) position
    And the fold treats it as the duplicate it is, not as a new event

  Scenario: A downgraded agentlemancer degrades honestly instead of mis-ordering
    # The archive's extension is its generation index, not "jsonl" — invisible to the
    # extension rule every agentlemancer ever shipped already applies.
    Given a Session has one live file and one rotated archive
    When an agentlemancer that predates rotation reads that Session's events
    Then it reads only the live file
    And it never mis-orders an archived line against a live one

  Scenario: At most two archived generations survive per Session
    Given a Session has rotated three times
    When the third rotation completes
    Then only the two highest-indexed archives remain
    And the live file is untouched

  Scenario: The highest archive index is never removed
    Given a Session has rotated past the archive cap
    When pruning runs
    Then the archive with the highest generation index is kept
    And only the oldest archives beyond the cap are removed

  Scenario: A rotation failure costs disk, never correctness
    Given a Session's live event file is over the rotation cap
    And the event root cannot be renamed into
    When the next poll tick completes
    Then a degradation notice is surfaced
    And the event log is still fully readable
    And no card state was fabricated

  Scenario: Startup backfill copes with an oversized file the same as a rotated one
    Given hook events were appended past the rotation cap while agentlemancer was not running
    When agentlemancer starts
    Then the current card states reflect every one of those events
