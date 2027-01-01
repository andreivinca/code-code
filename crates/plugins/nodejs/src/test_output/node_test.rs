//! What `node --test` prints: the tests in their suites as they end and then why some failed,
//! or, when nobody watches an older Node.js, TAP, which says that at each test. Neither names
//! the files.

mod spec;
mod tap;

use code_code_core::plugin::{TestReader, TestReading};

use spec::SpecReader;
use tap::TapReader;

/// The first line of TAP.
const TAP_START: &str = "TAP version ";

pub enum NodeTestReader {
    Spec(SpecReader),
    Tap(TapReader),
}

impl NodeTestReader {
    /// `root` is what the tests in no suite are in.
    pub fn new(root: &str) -> Self {
        Self::Spec(SpecReader::new(root))
    }
}

impl TestReader for NodeTestReader {
    fn read(&mut self, line: &str) -> Vec<TestReading> {
        match self {
            Self::Spec(spec) if line.starts_with(TAP_START) => {
                *self = Self::Tap(TapReader::new(spec.root()));
                Vec::new()
            }
            Self::Spec(spec) => spec.read(line),
            Self::Tap(tap) => tap.read(line),
        }
    }

    fn end(&mut self) -> Vec<TestReading> {
        match self {
            Self::Spec(spec) => spec.end(),
            Self::Tap(tap) => tap.end(),
        }
    }
}

/// Whether `title` is a file's: one without tests counts as a test of its name.
fn is_file(title: &str) -> bool {
    [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"].iter().any(|ending| title.ends_with(ending))
}
