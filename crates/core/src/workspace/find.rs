//! Searching the text of the project's files.

use serde::{Deserialize, Serialize};

use super::command::done;
use super::{Pending, Reply, Workspace};
use crate::explorer;
use crate::runtime;
use crate::search::{self, FileMatches, SearchOptions};

/// The matches of a search, and whether it stopped at the most matches it collects.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub files: Vec<FileMatches>,
    pub truncated: bool,
}

impl Workspace {
    /// `query` in the project's files (those of the explorer, so build output stays out).
    pub(super) fn search(&self, query: String, options: SearchOptions) -> Pending {
        let pattern = match search::build_regex(&query, options) {
            Ok(pattern) => pattern,
            Err(error) => return done(Err(anyhow::Error::msg(error))),
        };
        let mut files = Vec::new();
        if let Some(root) = &self.listing.tree {
            explorer::collect_files(root, &mut files);
        }
        let base = self.base_dir();
        Box::pin(async move {
            let (files, truncated) = runtime::background(move || search::search(&files, &base, &pattern)).await;
            Ok(Reply::Search(SearchResults { files, truncated }))
        })
    }
}
