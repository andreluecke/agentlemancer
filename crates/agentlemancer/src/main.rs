//! The canonical `agentlemancer` binary — a two-line caller of [`agentlemancer::real_main`].
//!
//! Everything it does lives in the library target; this file exists so that the name
//! `agentlemancer` — the one installed hook command lines embed, and the one
//! `CARGO_BIN_EXE_agentlemancer` names for the integration tests — is a real build target.

fn main() -> std::process::ExitCode {
    agentlemancer::real_main()
}
