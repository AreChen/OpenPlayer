//! User-selected, per-profile MCP and Skill integration. Registration only
//! edits files. Host authorization and process lifetime belong to the desktop.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

mod change;
mod config;
mod skill;
mod transfer;

use change::Change;
use config::Owner;

#[derive(Debug, Clone)]
pub struct Target {
    pub executable: PathBuf,
    pub profile: PathBuf,
    pub home: PathBuf,
    codex: Option<PathBuf>,
    claude: Option<PathBuf>,
    opencode: Option<PathBuf>,
    opencode_file: Option<PathBuf>,
    pi: Option<PathBuf>,
}

impl Target {
    /// Explicit paths ignore the process environment, including client overrides.
    pub fn new(executable: PathBuf, profile: PathBuf, home: PathBuf) -> Self {
        Self {
            executable,
            profile,
            home,
            codex: None,
            claude: None,
            opencode: None,
            opencode_file: None,
            pi: None,
        }
    }

    pub fn for_desktop(profile: PathBuf) -> io::Result<Self> {
        fn absolute(var: &str) -> Option<PathBuf> {
            env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        }
        let executable = env::current_exe()?
            .with_file_name(format!("openplayer-mcp{}", env::consts::EXE_SUFFIX));
        let home = env::home_dir().ok_or_else(|| io::Error::other("user home is unavailable"))?;
        Ok(Self {
            executable,
            profile,
            home,
            codex: absolute("CODEX_HOME"),
            claude: absolute("CLAUDE_CONFIG_DIR"),
            opencode: absolute("OPENCODE_CONFIG_DIR")
                .or_else(|| absolute("XDG_CONFIG_HOME").map(|p| p.join("opencode"))),
            opencode_file: absolute("OPENCODE_CONFIG"),
            pi: absolute("PI_CODING_AGENT_DIR"),
        })
    }

    fn validate(&self) -> io::Result<()> {
        if !self.home.is_absolute() || !self.executable.is_absolute() || !self.profile.is_absolute()
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Harness {
    Codex,
    ClaudeCode,
    OpenCode,
    Pi,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Missing,
    Installed,
    Disabled,
    NeedsRepair,
    Conflict,
}

/// Only pass static Markdown from validated packages that the host currently
/// authorizes for AI. Pass an empty list when access is revoked.
#[derive(Debug, Clone)]
pub struct PluginGuide {
    pub id: String,
    pub version: String,
    pub markdown: String,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    executable: PathBuf,
    config: PathBuf,
    skills: PathBuf,
    version: String,
    hashes: skill::Files,
}

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Install,
    Remove,
    Upgrade,
    Skills,
    Withdraw,
}

impl Harness {
    pub const ALL: [Self; 4] = [Self::Codex, Self::ClaudeCode, Self::OpenCode, Self::Pi];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Pi => "Pi",
        }
    }

    fn directory(self, target: &Target) -> PathBuf {
        let (custom, default) = match self {
            Self::Codex => (&target.codex, ".codex"),
            Self::ClaudeCode => (&target.claude, ".claude"),
            Self::OpenCode => (&target.opencode, ".config/opencode"),
            Self::Pi => (&target.pi, ".pi/agent"),
        };
        custom.clone().unwrap_or_else(|| target.home.join(default))
    }

    fn config_files(self, target: &Target) -> Vec<PathBuf> {
        let dir = self.directory(target);
        match self {
            Self::Codex => vec![dir.join("config.toml")],
            Self::ClaudeCode => vec![
                target
                    .claude
                    .as_ref()
                    .unwrap_or(&target.home)
                    .join(".claude.json"),
            ],
            Self::Pi => vec![dir.join("mcp.json")],
            Self::OpenCode => {
                let mut paths = vec![
                    dir.join("config.json"),
                    dir.join("opencode.json"),
                    dir.join("opencode.jsonc"),
                ];
                if let Some(path) = &target.opencode_file {
                    paths.retain(|p| p != path);
                    paths.push(path.clone());
                }
                paths
            }
        }
    }

    fn skills(self, target: &Target) -> PathBuf {
        if self == Self::Codex {
            target.home.join(".agents/skills")
        } else {
            self.directory(target).join("skills")
        }
    }

    fn receipt_path(self, target: &Target) -> PathBuf {
        target
            .profile
            .join("integrations")
            .join(format!("{self:?}.json"))
    }

    /// Read-only detection, including foreign entries and hand-edited Skills.
    pub fn status(self, target: &Target) -> io::Result<Status> {
        target.validate()?;
        match self.inspect(target) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Status::Conflict),
            result => result,
        }
    }

    fn inspect(self, target: &Target) -> io::Result<Status> {
        let receipt = parse(change::read(&self.receipt_path(target))?.as_deref())?;
        let config = self.configuration(
            target,
            Owner::Current(receipt.as_ref().map(|r| r.executable.as_path())),
            false,
        )?;
        let root = self.skills(target);
        let Some(old) = receipt else {
            skill::inspect(&root, &skill::Files::new())?;
            return Ok(Status::Missing);
        };
        if old.skills != root || old.config != config.change.path {
            return Ok(Status::Conflict);
        }
        if !skill::inspect(&root, &old.hashes)?
            || !config.present
            || !target.executable.is_file()
            || target.executable != old.executable
            || old.version != env!("CARGO_PKG_VERSION")
        {
            return Ok(Status::NeedsRepair);
        }
        Ok(if config.disabled {
            Status::Disabled
        } else {
            Status::Installed
        })
    }

    /// An explicit install also repairs missing files. Conflicts are never overwritten.
    pub fn install(self, target: &Target, guides: &[PluginGuide]) -> io::Result<()> {
        self.apply(target, guides, Operation::Install)
    }

    pub fn remove(self, target: &Target) -> io::Result<()> {
        self.apply(target, &[], Operation::Remove)
    }

    fn apply(self, target: &Target, guides: &[PluginGuide], op: Operation) -> io::Result<()> {
        target.validate()?;
        let path = self.receipt_path(target);
        if op != Operation::Install && !path.try_exists()? {
            return Ok(());
        }
        let dir = path.parent().ok_or_else(invalid)?;
        let _lock = lock_directory(dir)?;
        let before = change::read(&path)?;
        let receipt = parse(before.as_deref())?;
        if op != Operation::Install && receipt.is_none() {
            return Ok(());
        }
        let skills = self.skills(target);
        let mut changes = Vec::new();
        let mut record = if let Some(old) = receipt {
            if old.skills != skills {
                return Err(conflict(&skills));
            }
            old
        } else {
            Receipt {
                executable: target.executable.clone(),
                config: PathBuf::new(),
                skills: skills.clone(),
                version: String::new(),
                hashes: skill::Files::new(),
            }
        };
        let remove = op == Operation::Remove;
        if !matches!(op, Operation::Skills | Operation::Withdraw) {
            if !remove && !target.executable.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "openplayer-mcp is missing",
                ));
            }
            let owned = before.as_ref().map(|_| record.executable.as_path());
            let config = self.configuration(target, Owner::Current(owned), remove)?;
            if owned.is_some() && config.change.path != record.config {
                return Err(conflict(&record.config));
            }
            // Never resurrect a registration the user deleted on upgrade.
            if op == Operation::Upgrade && !config.present {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "MCP registration was removed",
                ));
            }
            record.executable.clone_from(&target.executable);
            record.config.clone_from(&config.change.path);
            changes.push(config.change);
        }
        if op == Operation::Withdraw {
            skill::withdraw(&skills, &mut record.hashes, guides, &mut changes)?;
        } else {
            record.hashes = skill::plan(
                &skills,
                &record.hashes,
                (!remove).then_some(guides),
                &mut changes,
            )?;
            record.version = env!("CARGO_PKG_VERSION").to_owned();
        }
        let after = if remove {
            None
        } else {
            Some(serde_json::to_string_pretty(&record)?)
        };
        changes.push(Change {
            path,
            before,
            after,
        });
        change::commit(changes)?;
        if remove {
            skill::tidy(&skills);
        }
        Ok(())
    }
}

fn lock_directory(dir: &Path) -> io::Result<fs::File> {
    fs::create_dir_all(dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("integration.lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn parse(text: Option<&str>) -> io::Result<Option<Receipt>> {
    text.map(serde_json::from_str)
        .transpose()
        .map_err(|_| invalid())
}

/// Reconcile managed registrations and both Skills after a player upgrade.
pub fn sync(target: &Target, guides: &[PluginGuide]) -> io::Result<()> {
    refresh(target, guides, Operation::Upgrade, false)
}

/// Only the opted-in desktop may take over a verified test registration.
pub fn sync_enabled(target: &Target, guides: &[PluginGuide]) -> io::Result<()> {
    refresh(target, guides, Operation::Upgrade, true)
}

/// Refresh the installed Skills after plugin, permission or AI changes.
pub fn sync_skills(target: &Target, guides: &[PluginGuide]) -> io::Result<()> {
    refresh(target, guides, Operation::Skills, false)
}

fn refresh(
    target: &Target,
    guides: &[PluginGuide],
    op: Operation,
    transfer: bool,
) -> io::Result<()> {
    target.validate()?;
    let mut result = Ok(());
    for client in Harness::ALL {
        // Failure in one client must not prevent a revocation in another.
        if transfer && !client.receipt_path(target).exists() {
            // Unmanaged clients are common. Leave conflicts visible in status
            // without raising a sync failure for unrelated client settings.
            if let Err(e) = client.transfer(target, guides)
                && !matches!(
                    e.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidData
                )
            {
                result = result.and(Err(e));
            }
            continue;
        }
        let attempt = client.apply(target, guides, op);
        if attempt.is_err() {
            // Even with a broken registration or an edited developer Skill,
            // remove revoked, unmodified plugin guides. Keep reporting the
            // original conflict so the user can repair the installation.
            let _ = client.apply(target, guides, Operation::Withdraw);
        }
        result = result.and(attempt);
    }
    result
}

fn conflict(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("conflicting client files at {}", path.display()),
    )
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid OpenPlayer integration data",
    )
}
