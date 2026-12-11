//! Exit codes: 0 ok, 2 partial success, 3 unsupported/DRM, 1 any other error.

use fincast_core::Error;

/// Everything worked.
pub const EXIT_OK: u8 = 0;
/// Something went wrong that is not covered below.
pub const EXIT_ERROR: u8 = 1;
/// Some items worked, some failed.
pub const EXIT_PARTIAL: u8 = 2;
/// Nothing worked because the content is protected or unsupported.
pub const EXIT_UNSUPPORTED: u8 = 3;

/// What a command achieved.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Items or steps that worked (including ones already done earlier).
    pub succeeded: u32,
    /// What failed, and why.
    pub failures: Vec<(String, Error)>,
    /// Failures that are not pipeline errors (for example a skipped folder).
    pub other_failures: u32,
}

impl Outcome {
    /// Records a failure.
    pub fn fail(&mut self, what: impl Into<String>, error: Error) {
        self.failures.push((what.into(), error));
    }

    /// The process exit code for this outcome.
    pub fn exit_code(&self) -> u8 {
        let failed = self.failures.len() as u32 + self.other_failures;
        if failed == 0 {
            EXIT_OK
        } else if self.succeeded > 0 {
            EXIT_PARTIAL
        } else if self.other_failures == 0
            && self.failures.iter().all(|(_, err)| err.is_unsupported())
        {
            EXIT_UNSUPPORTED
        } else {
            EXIT_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use fincast_core::Unsupported;

    use super::*;

    fn drm() -> Error {
        Unsupported::Drm("protected".into()).into()
    }

    fn other() -> Error {
        Error::Unavailable("gone".into())
    }

    #[test]
    fn exit_code_table() {
        let cases: Vec<(u32, Vec<Error>, u32, u8)> = vec![
            (0, vec![], 0, EXIT_OK),
            (3, vec![], 0, EXIT_OK),
            (2, vec![other()], 0, EXIT_PARTIAL),
            (2, vec![drm()], 0, EXIT_PARTIAL),
            (1, vec![], 1, EXIT_PARTIAL),
            (0, vec![drm()], 0, EXIT_UNSUPPORTED),
            (0, vec![drm(), drm()], 0, EXIT_UNSUPPORTED),
            (0, vec![drm(), other()], 0, EXIT_ERROR),
            (0, vec![other()], 0, EXIT_ERROR),
            (0, vec![drm()], 1, EXIT_ERROR),
            (0, vec![], 1, EXIT_ERROR),
        ];
        for (succeeded, errors, other_failures, expected) in cases {
            let outcome = Outcome {
                succeeded,
                failures: errors
                    .into_iter()
                    .map(|err| ("x".to_owned(), err))
                    .collect(),
                other_failures,
            };
            assert_eq!(outcome.exit_code(), expected, "{outcome:?}");
        }
    }
}
