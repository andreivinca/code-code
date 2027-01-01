//! What an argument is when a call leaves it out, for the tools whose schema says so and
//! whose handler takes it.

/// Seconds to wait at most for a build, and for what it starts.
pub(crate) const BUILD_TIMEOUT: u64 = 600;
/// Seconds to wait at most for a test run to end.
pub(crate) const TESTS_TIMEOUT: u64 = 600;
/// Seconds to wait at most for an agent to finish its turn.
pub(crate) const CHAT_TIMEOUT: u64 = 600;
/// Seconds to wait at most for an app to pause.
pub(crate) const DEBUG_TIMEOUT: u64 = 30;
/// Seconds to wait at most for something to happen.
pub(crate) const EVENTS_TIMEOUT: u64 = 60;
/// Seconds to wait at most for the language server to load the project and answer.
pub(crate) const LANGUAGE_SERVER_TIMEOUT: u64 = 120;
/// Seconds to wait at most for a plugin's tree to be read.
pub(crate) const TREE_TIMEOUT: u64 = 30;
/// Seconds to wait at most for a query's results.
pub(crate) const QUERY_TIMEOUT: u64 = 300;
/// Seconds to wait at most for what else a plugin does: a tree item's action, a view read or applied.
pub(crate) const VIEW_TIMEOUT: u64 = 120;

/// A build's diagnostics listed at most.
pub(crate) const BUILD_DIAGNOSTICS: usize = 200;
/// The language server's diagnostics listed at most.
pub(crate) const LIVE_DIAGNOSTICS: usize = 100;
/// Symbols found by name listed at most.
pub(crate) const FOUND_SYMBOLS: usize = 50;
/// Matches of a search in the files listed at most.
pub(crate) const SEARCH_MATCHES: usize = 200;
/// Levels of the explorer's tree below the row listed.
pub(crate) const EXPLORER_DEPTH: u64 = 3;
/// Lines of a file read at most.
pub(crate) const FILE_LINES: usize = 2000;
/// Lines of a terminal's output read, from its end.
pub(crate) const TERMINAL_LINES: usize = 200;
/// Rows of a view, or completions, listed at most.
pub(crate) const VIEW_ROWS: usize = 100;
