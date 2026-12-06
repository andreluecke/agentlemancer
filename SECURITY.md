# Security policy

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: open the repository's **Security** tab and
choose **Report a vulnerability**. Do not open a public issue for a vulnerability.

Include what you found, how to reproduce it, and which version or commit you ran. This is a
one-maintainer project; reports are handled on a best-effort basis, and a fix is announced in the
changelog once it is released.

## Supported versions

Only the latest release and the `main` branch receive fixes.

## What counts

agentlemancer reads other programs' files, runs `wezterm`, `git` and `gh`, installs hooks into
agent configurations, and draws foreign text in a terminal. Reports we especially want:

- Foreign text (a session title, a branch name, a pane's screen) that reaches the terminal as
  control sequences instead of inert text.
- An installed hook or plugin that can block, slow down or change the behaviour of the agent it is
  installed into.
- A write outside the paths agentlemancer documents (its data and config directories, the
  Integration files it shows before installing, worktrees you asked it to create or remove).
- A command-line argument, environment value or file content that makes agentlemancer run a command
  you did not ask for.
