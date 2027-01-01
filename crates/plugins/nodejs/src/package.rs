//! A Node.js package as its `package.json` describes it, and the package manager
//! its folder uses.

use std::fmt;
use std::path::Path;

use anyhow::Context as _;
use serde::Deserialize;
use serde::de::{MapAccess, Visitor};

/// The parts of `package.json` the plugin reads.
pub struct Package {
    pub name: Option<String>,
    /// The scripts by name, in the file's order.
    pub scripts: Vec<(String, String)>,
    /// Whether it lists packages to install.
    pub has_dependencies: bool,
    pub manager: PackageManager,
}

impl Package {
    /// The package in `dir`.
    pub fn read(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join("package.json");
        let text = std::fs::read_to_string(&path).with_context(|| format!("Could not read {}", path.display()))?;
        let file: PackageFile = serde_json::from_str(&text).with_context(|| format!("{} is not valid JSON", path.display()))?;
        let has_dependencies = [&file.dependencies, &file.dev_dependencies, &file.optional_dependencies, &file.peer_dependencies]
            .iter()
            .any(|list| list.as_ref().is_some_and(|list| !list.is_empty()));
        let manager = PackageManager::of(dir, file.package_manager.as_deref());
        Ok(Self { name: file.name, scripts: file.scripts.map(|s| s.0).unwrap_or_default(), has_dependencies, manager })
    }

    /// The script that tests it, but for the one npm writes into a new package, which only
    /// says that there is none.
    pub fn test_script(&self) -> Option<&str> {
        self.script("test").filter(|script| !script.contains("no test specified"))
    }

    pub fn script(&self, name: &str) -> Option<&str> {
        self.scripts.iter().find(|(script, _)| script == name).map(|(_, command)| command.as_str())
    }
}

/// `package.json` as serde reads it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackageFile {
    name: Option<String>,
    scripts: Option<Scripts>,
    package_manager: Option<String>,
    dependencies: Option<serde_json::Map<String, serde_json::Value>>,
    dev_dependencies: Option<serde_json::Map<String, serde_json::Value>>,
    optional_dependencies: Option<serde_json::Map<String, serde_json::Value>>,
    peer_dependencies: Option<serde_json::Map<String, serde_json::Value>>,
}

/// The `scripts` object, kept in the file's order (serde_json's maps sort their keys).
struct Scripts(Vec<(String, String)>);

impl<'de> Deserialize<'de> for Scripts {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder;

        impl<'de> Visitor<'de> for InOrder {
            type Value = Scripts;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an object of script names and commands")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Scripts, A::Error> {
                let mut scripts = Vec::new();
                while let Some((name, command)) = map.next_entry::<String, String>()? {
                    scripts.push((name, command));
                }
                Ok(Scripts(scripts))
            }
        }

        deserializer.deserialize_map(InOrder)
    }
}

/// The tool that installs a package's dependencies and runs its scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

impl PackageManager {
    /// The one `package.json`'s `packageManager` field names (`pnpm@9.1.0`), else the
    /// one whose lock file the folder has, else npm.
    fn of(dir: &Path, declared: Option<&str>) -> Self {
        let named = declared.and_then(|declared| match declared.split('@').next().unwrap_or_default() {
            "npm" => Some(Self::Npm),
            "pnpm" => Some(Self::Pnpm),
            "yarn" => Some(Self::Yarn),
            "bun" => Some(Self::Bun),
            _ => None,
        });
        let locked = || {
            [("pnpm-lock.yaml", Self::Pnpm), ("yarn.lock", Self::Yarn), ("bun.lock", Self::Bun), ("bun.lockb", Self::Bun), ("package-lock.json", Self::Npm)]
                .into_iter()
                .find(|(lock, _)| dir.join(lock).is_file())
                .map(|(_, manager)| manager)
        };
        named.or_else(locked).unwrap_or(Self::Npm)
    }

    /// Its name, as users type it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }

    /// The command line that runs the `test` script, with `args`.
    pub fn test_command(self, args: &str) -> String {
        let command = match self {
            // `bun test` is Bun's own test runner.
            Self::Bun => "bun run test".to_string(),
            manager => format!("{} test", manager.name()),
        };
        self.with_args(&command, args)
    }

    /// The command line that runs `program`, one of a dependency, with its arguments; a
    /// variable set before it stays before it.
    pub fn program_command(self, program: &str) -> String {
        let start = match self {
            // Never one that is not installed.
            Self::Npm => "npx --no-install",
            Self::Pnpm => "pnpm exec",
            Self::Yarn => "yarn run",
            Self::Bun => "bun run",
        };
        let words: Vec<&str> = program.split_whitespace().collect();
        let variables = words.iter().take_while(|word| word.contains('=')).count();
        let (variables, words) = words.split_at(variables);
        // Node.js itself is no dependency.
        let start = (words.first() != Some(&"node")).then_some(start);
        variables.iter().copied().chain(start).chain(words.iter().copied()).collect::<Vec<_>>().join(" ")
    }

    /// `command`, which runs a script with this tool, with more `args` for the script.
    pub fn with_args(self, command: &str, args: &str) -> String {
        let start = match self {
            Self::Npm if !args.is_empty() && !command.contains(" -- ") => " --",
            _ => "",
        };
        format!("{command}{start} {args}").trim_end().to_string()
    }

    /// The program a terminal starts: on Windows the `.cmd` launchers npm installs.
    pub fn program(self) -> String {
        match (self, cfg!(windows)) {
            (Self::Bun, true) => "bun.exe".into(),
            (_, true) => format!("{}.cmd", self.name()),
            (_, false) => self.name().into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_package(files: &[(&str, &str)]) -> (std::path::PathBuf, anyhow::Result<Package>) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("code-code-node-package-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let package = Package::read(&dir);
        (dir, package)
    }

    #[test]
    fn keeps_scripts_in_file_order() {
        let (dir, package) = read_package(&[("package.json", r#"{ "name": "web", "scripts": { "dev": "vite", "build": "tsc && vite build", "a": "x" }, "devDependencies": { "vite": "^7" } }"#)]);
        let package = package.unwrap();
        assert_eq!(package.name.as_deref(), Some("web"));
        let names: Vec<&str> = package.scripts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["dev", "build", "a"]);
        assert_eq!(package.script("build"), Some("tsc && vite build"));
        assert!(package.has_dependencies);
        assert_eq!(package.manager, PackageManager::Npm);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_the_package_manager() {
        let (dir, package) = read_package(&[("package.json", "{}"), ("yarn.lock", "")]);
        let package = package.unwrap();
        assert_eq!(package.manager, PackageManager::Yarn);
        assert!(package.scripts.is_empty());
        assert!(!package.has_dependencies);
        std::fs::remove_dir_all(dir).unwrap();

        let (dir, package) = read_package(&[("package.json", r#"{ "packageManager": "pnpm@9.1.0" }"#), ("yarn.lock", "")]);
        assert_eq!(package.unwrap().manager, PackageManager::Pnpm);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_package_has_no_tests_yet() {
        let script = |script: &str| {
            let (dir, package) = read_package(&[("package.json", &format!(r#"{{ "scripts": {{ "test": "{script}" }} }}"#))]);
            std::fs::remove_dir_all(dir).unwrap();
            package.unwrap().test_script().map(str::to_string)
        };
        assert_eq!(script("jest").as_deref(), Some("jest"));
        assert_eq!(script(r#"echo \"Error: no test specified\" && exit 1"#), None);
    }

    #[test]
    fn each_manager_hands_the_script_its_arguments() {
        assert_eq!(PackageManager::Npm.test_command("--verbose"), "npm test -- --verbose");
        assert_eq!(PackageManager::Npm.with_args("npm test -- --verbose", "-t a"), "npm test -- --verbose -t a");
        assert_eq!(PackageManager::Npm.test_command(""), "npm test");
        assert_eq!(PackageManager::Pnpm.test_command("--verbose"), "pnpm test --verbose");
        assert_eq!(PackageManager::Bun.test_command(""), "bun run test");
    }

    #[test]
    fn rejects_broken_json() {
        let (dir, package) = read_package(&[("package.json", "{ \"scripts\": ")]);
        assert!(package.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_program_of_a_dependency_runs_after_the_variables_set_for_it() {
        assert_eq!(PackageManager::Npm.program_command("vitest list"), "npx --no-install vitest list");
        assert_eq!(PackageManager::Pnpm.program_command("TZ=UTC jest --listTests"), "TZ=UTC pnpm exec jest --listTests");
        assert_eq!(PackageManager::Npm.program_command("node node_modules/jest/bin/jest.js --listTests"), "node node_modules/jest/bin/jest.js --listTests");
    }
}
