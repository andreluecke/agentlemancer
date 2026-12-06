//! The short `gentle` binary — the same program as `agentlemancer`, spelled for humans at the prompt.
//!
//! A two-line caller of [`agentlemancer::real_main`], exactly like `agentlemancer`'s own `main.rs`: the two
//! names cannot drift apart because there is only one implementation to drift from. `agentlemancer`
//! stays canonical — hook command lines embed *its* absolute path (a one-way door), never this
//! one.

fn main() -> std::process::ExitCode {
    agentlemancer::real_main()
}
