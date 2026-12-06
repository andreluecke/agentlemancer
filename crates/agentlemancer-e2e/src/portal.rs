// OBSOLETE — emptied, not deleted, so the move is reviewable in one diff.
//
// The portal renderer that lived here was the spike's prototype. It shipped: it is now
// `agentlemancer_system::portal` (pure frames in `portal/frames.rs`, the tty-device writes in
// `portal.rs`), reached by users through `[portal] animation = true` in `config.toml`. Its pure
// invariant tests moved with it and are unit tests of that crate now; `tests/portal_animation_mechanics.rs`
// keeps the `#[ignore]`d mechanics half and drives the shipped module.
//
// This file is no longer a module of this crate (`lib.rs`'s `pub mod portal;` is gone) and can
// be removed outright by whoever lands the next change here.
