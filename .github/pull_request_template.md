<!-- What this changes and why. Link the issue (`Fixes #123`) and name the ADR it implements or amends. -->

## Checklist

- [ ] `scripts/battery-test.sh` is green: tests, zero clippy warnings, `cargo fmt`, rustdoc.
- [ ] New behaviour has tests through the public interface, isolated in their own temp dirs, waiting
      on state rather than sleeping. No test is skipped, disabled or weakened.
- [ ] The rules in `AGENTS.md` and `docs/PRINCIPLES.md` hold: never lie about state, no panics or
      `unwrap` on input, another program's bytes reach the terminal only through the inert boundary
      (ADR-0026).
- [ ] Documents the change makes false are updated: `README.md`, `docs/*.md`, `CONTEXT.md`,
      `docs/ARCHITECTURE.md`, `docs/blast-radius.md`, the ADR it amends.
- [ ] `CHANGELOG.md` has an entry if this changes a key, a configuration field or an on-disk format,
      naming its ADR.
- [ ] No machine or personal details (host names, home paths, private addresses) in code, fixtures,
      docs or commit messages.
- [ ] A new dependency is explained here, and `cargo deny` passes.

The full list, and the recipes for a new key or a detail-pane fact, are in `CONTRIBUTING.md`.
