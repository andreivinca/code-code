//! Make augments the language plugin, including plain folders. Never invoke
//! make for discovery: even a dry run can execute $(shell ...) or recursive make.
use super::{BuildPlan, CommandLine, Marker, RunChoice, RunMenu, RunSection, Settings, save_text, saved_text};
use std::io::Read;
use std::path::Path;

pub const KIND: &str = "make";
pub const TASK: &str = "Make task";
pub const STOP: &str = "Make stop";
const NAMES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];
pub(crate) const MARKERS: [Marker; 3] = [Marker::Name(NAMES[0]), Marker::Name(NAMES[1]), Marker::Name(NAMES[2])];
const START: [&str; 4] = ["dev", "run", "start", "up"];
/// The targets listed first after those of [`START`].
const COMMON: [&str; 3] = ["build", "test", "lint"];
const LIMIT: u64 = 1024 * 1024;

#[derive(Default)]
pub(crate) struct Make {
    /// Which reading of the targets began last.
    reading: u64,
    targets: Vec<String>,
    task: Option<String>,
    stops: std::collections::BTreeMap<String, String>,
}

pub(crate) fn matches(path: &Path) -> bool {
    path.file_name().and_then(|s| s.to_str()).is_some_and(|s| NAMES.contains(&s))
}

/// Whether `section` of a run menu is one of Make's.
pub(crate) fn is_section(section: &str) -> bool {
    matches!(section, TASK | STOP)
}

pub(crate) fn load(dir: &Path) -> Vec<String> {
    for name in NAMES {
        let path = dir.join(name);
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() > LIMIT {
            break;
        }
        let mut text = String::new();
        if let Ok(file) = std::fs::File::open(path)
            && file.take(LIMIT + 1).read_to_string(&mut text).is_ok()
            && text.len() as u64 <= LIMIT
        {
            return parse(&text);
        }
        break;
    }
    Vec::new()
}

// Explicit goals only. Keep continuations of recipes and variable assignments
// out of the rule parser. Bound the menu as it also travels to remote clients.
fn parse(text: &str) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut logical = String::new();
    let mut define = 0usize;
    for line in text.lines() {
        if let Some(part) = line.strip_suffix('\\') {
            logical.push_str(part);
            logical.push(' ');
            continue;
        }
        logical.push_str(line);
        let rule = std::mem::take(&mut logical);
        if rule.starts_with('\t') {
            continue;
        }
        let rule = rule.split('#').next().unwrap().trim();
        match rule.split_whitespace().next() {
            Some("define") => define += 1,
            Some("endef") => {
                define = define.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if define != 0 {
            continue;
        }
        let Some((left, right)) = rule.split_once(':') else {
            continue;
        };
        if left.contains(['=', '$', '%']) || right.trim_start_matches(':').starts_with('=') {
            continue;
        }
        let goals = if left.trim() == ".PHONY" {
            right.split(';').next().unwrap()
        } else {
            left
        };
        for goal in goals.split_whitespace() {
            if goal.len() <= 128 && !goal.starts_with(['-', '.']) && goal.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./+".contains(&b)) {
                names.insert(goal.to_owned());
                if names.len() == 512 {
                    break;
                }
            }
        }
        if names.len() == 512 {
            break;
        }
    }
    let mut targets: Vec<_> = names.into_iter().collect();
    targets.sort_by_key(|s| START.iter().chain(&COMMON).chain(&["clean"]).position(|&n| n == s).unwrap_or(usize::MAX));
    targets
}

fn is_stop(goal: &str) -> bool {
    goal.split(['-', '_']).any(|w| matches!(w, "down" | "stop" | "shutdown"))
}

impl Make {
    pub fn has_targets(&self) -> bool {
        !self.targets.is_empty()
    }

    /// The targets are being read again; which reading it is.
    pub fn begin_reading(&mut self) -> u64 {
        self.reading += 1;
        self.reading
    }

    /// Take the `targets` that `reading` found, unless a later one began; whether they changed.
    pub fn take(&mut self, reading: u64, targets: Vec<String>) -> bool {
        if self.reading != reading || self.targets == targets {
            return false;
        }
        self.targets = targets;
        true
    }

    pub fn restore(&mut self, saved: &Settings) {
        self.task = saved_text(saved, "make_task").map(str::to_owned);
        self.stops = saved.get("make_stops").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    }

    pub fn save(&self, saved: &mut Settings) {
        save_text(saved, "make_task", self.task.as_deref());
        if self.stops.is_empty() {
            saved.remove("make_stops");
        } else {
            saved.insert("make_stops".into(), serde_json::json!(self.stops));
        }
    }

    fn task(&self, native: bool) -> Option<&str> {
        self.task.as_deref().or_else(|| self.targets.first().filter(|s| !native && START.contains(&s.as_str())).map(String::as_str))
    }

    pub fn menu(&self, native: Option<RunMenu>) -> Option<RunMenu> {
        if self.targets.is_empty() {
            return native;
        }
        let task = self.task(native.is_some());
        let mut tasks = vec![];
        if let Some(menu) = &native {
            tasks.push(RunChoice { id: String::new(), label: format!("Project · {}", menu.label), checked: task.is_none() });
        }
        tasks.extend(self.targets.iter().map(|name| RunChoice { id: name.clone(), label: format!("make {name}"), checked: Some(name.as_str()) == task }));
        let mut menu = native.unwrap_or_else(|| RunMenu { label: "Choose a task".into(), detail: "Make".into(), sections: vec![] });
        let featured = [""].iter().chain(&START).chain(&COMMON).map(ToString::to_string).collect();
        menu.sections.push(RunSection { featured, ..RunSection::single(TASK, tasks) });
        if let Some(task) = task {
            menu.label = format!("make {task}");
            let stop = self.stops.get(task);
            menu.detail = stop.map_or_else(|| "Make".into(), |s| format!("Stop · make {s}"));
            let mut stops = vec![RunChoice { id: String::new(), label: "Stop process only".into(), checked: stop.is_none() }];
            stops.extend(self.targets.iter().filter(|s| *s != task && is_stop(s)).map(|s| RunChoice {
                id: s.clone(),
                label: format!("make {s}"),
                checked: Some(s) == stop,
            }));
            if stops.len() > 1 || stop.is_some() {
                menu.sections.push(RunSection::single(STOP, stops));
            }
        }
        Some(menu)
    }

    pub fn select(&mut self, native: bool, options: &[(String, String)]) -> anyhow::Result<()> {
        let mut task = self.task.clone();
        let mut stop = None;
        let mut use_native = false;
        for (section, value) in options {
            let name = if section == STOP && value == "Stop process only" {
                ""
            } else {
                value.strip_prefix("make ").unwrap_or(value)
            };
            anyhow::ensure!(name.is_empty() || self.targets.iter().any(|t| t == name), "Unknown Make target '{name}'");
            match section.as_str() {
                TASK if name.is_empty() && native => {
                    task = None;
                    use_native = true;
                }
                TASK if !name.is_empty() => task = Some(name.to_string()),
                STOP => stop = Some(name),
                _ => anyhow::bail!("Choose Make options separately from project options"),
            }
        }
        if let Some(stop) = stop {
            anyhow::ensure!(!use_native, "Select a Make task first");
            let key = task.as_deref().or_else(|| self.task(native)).ok_or_else(|| anyhow::anyhow!("Select a Make task first"))?.to_owned();
            if stop.is_empty() {
                self.stops.remove(&key);
            } else {
                anyhow::ensure!(stop != key && is_stop(stop), "Invalid Make stop target");
                self.stops.insert(key, stop.to_owned());
            }
        }
        self.task = task;
        Ok(())
    }

    pub fn native_selected(&mut self) {
        self.task = None;
    }

    pub fn plan(&self, dir: &Path, native: bool, build: bool) -> anyhow::Result<Option<(BuildPlan, Option<BuildPlan>)>> {
        if self.targets.is_empty() || (native && self.task.is_none()) {
            return Ok(None);
        }
        let goal = if build {
            "build"
        } else {
            self.task(native).ok_or_else(|| anyhow::anyhow!("Choose a Make task first"))?
        };
        let command = |name: &str| -> anyhow::Result<BuildPlan> {
            anyhow::ensure!(self.targets.iter().any(|s| s == name), "No Make target '{name}' in this folder");
            Ok(BuildPlan { dir: dir.to_owned(), command: CommandLine::new("make", vec!["--".into(), name.to_owned()]) })
        };
        let stop = if build {
            None
        } else {
            self.stops.get(goal).map(|name| command(name)).transpose()?
        };
        Ok(Some((command(goal)?, stop)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_safe_goals() {
        let text = ".PHONY: test dev \\\n lint\r\nfoo bar:: dep\n\t@echo fake: hi\nOUT := a:b\nVAR ::= hi\n%.o: %.c\n$(X): x\n--file: bad\ndefine hi\nhidden: hi\nendef\n# skip: this\ndev: ; echo hi";
        assert_eq!(parse(text), ["dev", "test", "lint", "bar", "foo"]);
    }

    #[test]
    fn native_and_make_choices_persist_and_validate_atomically() {
        let targets = parse("dev down dev-mt mt-down test:");
        let mut make = Make { targets: targets.clone(), ..Default::default() };
        let dir = Path::new(".");
        assert!(make.plan(dir, true, false).unwrap().is_none());
        assert_eq!(make.menu(None).unwrap().label, "make dev");
        assert!(make.plan(dir, false, false).unwrap().unwrap().1.is_none());
        make.select(true, &[(STOP.into(), "mt-down".into()), (TASK.into(), "dev-mt".into())]).unwrap();
        assert!(make.select(true, &[(TASK.into(), "test".into()), (STOP.into(), "--file".into())]).is_err());
        let mut saved = Settings::new();
        make.save(&mut saved);
        let mut restored = Make { targets, ..Default::default() };
        restored.restore(&saved);
        let (run, stop) = restored.plan(dir, true, false).unwrap().unwrap();
        assert_eq!(run.command.args, ["--", "dev-mt"]);
        assert_eq!(stop.unwrap().command.args, ["--", "mt-down"]);
        restored.select(true, &[(TASK.into(), "test".into())]).unwrap();
        assert!(restored.plan(dir, true, false).unwrap().unwrap().1.is_none());
        restored.select(true, &[(TASK.into(), String::new())]).unwrap();
        assert!(restored.plan(dir, true, false).unwrap().is_none());
    }
}
