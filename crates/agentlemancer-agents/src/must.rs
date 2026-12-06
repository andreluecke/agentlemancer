//! Test-only unwrapping for the readers' inline tests: a failed step panics naming what failed,
//! without `unwrap`/`expect` (which the workspace's lint set denies).

use std::fmt::Debug;

/// A value a test needs: the success, or a panic that says what was not.
pub(crate) trait Must<T> {
    /// The value, or a panic naming the failure.
    fn must(self) -> T;
}

impl<T, E: Debug> Must<T> for Result<T, E> {
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("a step the test needs failed: {error:?}"),
        }
    }
}

impl<T> Must<T> for Option<T> {
    fn must(self) -> T {
        match self {
            Some(value) => value,
            None => panic!("a value the test needs was absent"),
        }
    }
}
