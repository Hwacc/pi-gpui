//! What `pi config` does: the extensions, skills and prompt templates of a pi
//! setup or a project, switched on and off in pi's own settings files.
//!
//! `pi config` is a list in a terminal. The app runs pi with an extension of
//! its own instead (`extensions/pi-gpui-config.ts`), which asks pi's modules
//! for the list, writes the files with them and ends before pi does anything
//! else. That works the same for a pi on another machine.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::pi::{self, Installation};
use crate::remote_path;

const SOURCE: &str = include_str!("../extensions/pi-gpui-config.ts");
/// Before the answer in what pi prints.
const MARK: &str = "pi-gpui-config:";
/// pi starts for it, maybe on a busy machine far away.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Extensions,
    Skills,
    Prompts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Builtin,
    Package,
    Folder,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Extensions, Self::Skills, Self::Prompts];

    /// The word of pi's settings files.
    fn word(self) -> &'static str {
        match self {
            Self::Extensions => "extensions",
            Self::Skills => "skills",
            Self::Prompts => "prompts",
        }
    }
}

/// An extension, a skill or a prompt template.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    /// What pi knows it by.
    pub path: String,
    pub name: String,
    pub source: Source,
    /// The package or the folder it comes from.
    pub from: String,
    pub enabled: bool,
    /// On in the setup; `None` for what only the project has.
    pub setup: Option<bool>,
    /// What the project itself says; `None` for nothing.
    pub own: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigFile {
    pub path: PathBuf,
    pub exists: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// pi reads the settings and resources of the project. Always false for a
    /// setup.
    pub trusted: bool,
    pub agent_dir: PathBuf,
    pub settings: ConfigFile,
    pub models: ConfigFile,
    pub items: Vec<Item>,
}

/// On, off, or `None` for as in the setup, which only a project can say.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: Kind,
    pub path: String,
    pub value: Option<bool>,
}

impl ConfigFile {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            path: value["path"].as_str()?.into(),
            exists: value["exists"] == true,
        })
    }
}

impl Item {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_string);
        Some(Self {
            kind: Kind::ALL
                .into_iter()
                .find(|kind| value["type"] == kind.word())?,
            path: text("path")?,
            name: text("name")?,
            source: match value["source"].as_str()? {
                "builtin" => Source::Builtin,
                "package" => Source::Package,
                _ => Source::Folder,
            },
            from: text("from").unwrap_or_default(),
            enabled: value["enabled"].as_bool()?,
            setup: value["setup"].as_bool(),
            own: value["own"].as_bool(),
        })
    }
}

impl Config {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            trusted: value["trusted"] == true,
            agent_dir: value["agentDir"].as_str()?.into(),
            settings: ConfigFile::read(&value["settings"])?,
            models: ConfigFile::read(&value["models"])?,
            items: value["items"]
                .as_array()?
                .iter()
                .filter_map(Item::read)
                .collect(),
        })
    }

    /// Shows a change before pi has written it.
    pub fn apply(&mut self, change: &Change, of_project: bool) {
        let Some(item) = self
            .items
            .iter_mut()
            .find(|item| item.kind == change.kind && item.path == change.path)
        else {
            return;
        };
        if of_project {
            item.own = change.value;
        }
        item.enabled = change.value.or(item.setup).unwrap_or(true);
    }
}

/// Makes `changes` in the files of the setup, or of `project`, and lists what
/// there is. `trust` tells pi to trust the project. Blocking.
pub fn run(
    installation: &Installation,
    project: Option<&Path>,
    changes: &[Change],
    trust: bool,
) -> Result<Config, String> {
    let changes: Vec<Value> = changes
        .iter()
        .map(|change| {
            json!({ "type": change.kind.word(), "path": change.path, "value": change.value })
        })
        .collect();
    let request = json!({
        "project": project.map(remote_path::there),
        "changes": changes,
        "trust": trust,
    });
    let request = base64::engine::general_purpose::STANDARD.encode(request.to_string());
    let extension = pi::place_extension(installation, "pi-gpui-config.ts", SOURCE)?;
    let output = installation
        .run(
            &[
                "--mode",
                "rpc",
                "--no-session",
                "--offline",
                // Only ours: others could be what the person wants to switch off.
                "--no-extensions",
                "--no-skills",
                "--no-prompt-templates",
                "--no-themes",
                "--no-context-files",
                "--extension",
                &extension,
                "--pi-gpui-config",
                &request,
            ],
            TIMEOUT,
        )
        .map_err(|error| error.to_string())?;
    parse(&String::from_utf8_lossy(&output.stdout)).unwrap_or_else(|| {
        let printed = String::from_utf8_lossy(&output.stderr);
        let last = printed
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty());
        Err(last.map_or_else(|| output.status.clone(), str::to_string))
    })
}

/// `None` when pi never came to the answer.
fn parse(printed: &str) -> Option<Result<Config, String>> {
    let answer = printed.lines().find_map(|line| line.strip_prefix(MARK))?;
    let answer: Value = match serde_json::from_str(answer) {
        Ok(answer) => answer,
        Err(error) => return Some(Err(error.to_string())),
    };
    Some(match answer["error"].as_str() {
        Some(error) => Err(error.to_string()),
        None => Config::read(&answer).ok_or_else(|| answer.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"trusted":true,"agentDir":"/home/me/.pi/agent",
        "settings":{"path":"/code/app/.pi/settings.json","exists":true},
        "models":{"path":"/home/me/.pi/agent/models.json","exists":false},
        "items":[
          {"type":"extensions","path":"builtin:mcp","name":"mcp","source":"builtin","from":"",
           "enabled":false,"setup":true,"own":false},
          {"type":"skills","path":"/code/app/.pi/skills/x/SKILL.md","name":"x","source":"folder",
           "from":"/code/app/.pi/skills","enabled":true,"setup":null,"own":null}]}"#;

    #[test]
    fn reads_the_answer_among_other_output() {
        let line = ANSWER.replace('\n', " ");
        let config = parse(&format!("a warning\n\n{MARK}{line}\n"))
            .unwrap()
            .unwrap();
        assert!(config.trusted);
        assert!(!config.models.exists);
        assert_eq!(config.items[0].source, Source::Builtin);
        assert_eq!(
            (config.items[0].setup, config.items[0].own),
            (Some(true), Some(false))
        );
        assert_eq!(config.items[1].kind, Kind::Skills);
        assert_eq!(
            parse(&format!("{MARK}{{\"error\":\"no\"}}")),
            Some(Err("no".to_string()))
        );
        assert_eq!(parse("nothing"), None);
    }

    #[test]
    fn a_change_shows_before_it_is_written() {
        let answer: Value = serde_json::from_str(ANSWER).unwrap();
        let mut config = Config::read(&answer).unwrap();
        let mut change = Change {
            kind: Kind::Extensions,
            path: "builtin:mcp".into(),
            value: None,
        };
        // Back to what the setup says.
        config.apply(&change, true);
        assert_eq!((config.items[0].own, config.items[0].enabled), (None, true));
        change.value = Some(false);
        config.apply(&change, false);
        assert_eq!(
            (config.items[0].own, config.items[0].enabled),
            (None, false)
        );
    }
}
