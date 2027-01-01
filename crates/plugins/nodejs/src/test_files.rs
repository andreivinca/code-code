//! The test files Node.js's own runner looks for, for it lists no tests.

use std::path::{Path, PathBuf};

use code_code_core::explorer::collect_files;
use code_code_core::paths;
use code_code_core::plugin::{Scan, TestGroup};

/// What the names of scripts end with, TypeScript's included, which Node.js runs as they are.
const SCRIPTS: [&str; 6] = [".js", ".cjs", ".mjs", ".ts", ".cts", ".mts"];

/// The folder whose scripts are all tests.
const TESTS_FOLDER: &str = "test";

/// Whether `script`, a `node --test`, names no files, so that Node.js looks for all.
pub fn are_all_run_by(script: &str) -> bool {
    script.split_whitespace().skip(1).all(|word| word.starts_with("--"))
}

/// The files `node --test` runs in the folder `dir`, each a group whose tests are not known;
/// those in `installed` are not looked at.
pub fn find(dir: &Path, installed: PathBuf) -> Vec<TestGroup> {
    let mut files = Vec::new();
    collect_files(&Scan::of_folder(dir, vec![installed]).root, &mut files);
    let names = files.iter().filter_map(|file| paths::relative_to(file, dir)).map(|file| file.to_string_lossy().replace('\\', "/"));
    let mut groups: Vec<TestGroup> = names.filter(|name| is_test(name)).map(|name| TestGroup { name, tests: Vec::new() }).collect();
    groups.sort_by(|a, b| a.name.cmp(&b.name));
    groups
}

/// Whether the file `path`, from the package's folder and with `/` between folders, is one
/// of tests.
fn is_test(path: &str) -> bool {
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", path));
    let Some(name) = SCRIPTS.iter().find_map(|ending| file.strip_suffix(ending)).filter(|name| !name.ends_with(".d")) else {
        return false;
    };
    let is_named_so = name == "test" || name.starts_with("test-") || [".test", "-test", "_test"].iter().any(|ending| name.ends_with(ending));
    is_named_so || folders.split('/').any(|folder| folder == TESTS_FOLDER)
}

#[cfg(test)]
mod tests {
    use super::{are_all_run_by, is_test};

    #[test]
    fn test_files_are_known_by_their_name_or_their_folder() {
        for file in ["cart.test.js", "src/cart-test.mjs", "src/cart_test.ts", "test.cjs", "test-cart.js", "test/helpers/cart.js"] {
            assert!(is_test(file), "{file}");
        }
        for file in ["cart.js", "src/latest.js", "tests/cart.js", "cart.test.json", "test/types.d.ts", "testing.js"] {
            assert!(!is_test(file), "{file}");
        }
    }

    #[test]
    fn nodejs_looks_for_the_files_a_script_does_not_name() {
        assert!(are_all_run_by("node --test") && are_all_run_by("node --test --experimental-strip-types"));
        assert!(!are_all_run_by("node --test src/") && !are_all_run_by("node --import tsx --test"));
    }
}
