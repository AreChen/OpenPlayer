//! Edit just the owned stdio command. In particular, never turn a disabled
//! server back on. OpenCode has both flat and nested MCP registries.
use std::{
    io,
    path::{Path, PathBuf},
};

use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstNode, CstObject, CstObjectProp, CstRootNode},
};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, value};

use super::{
    Harness, Target,
    change::{self, Change},
    conflict, invalid,
};

const SERVER: &str = "openplayer";
const PROFILE: &str = "--profile";

pub(super) struct Config {
    pub change: Change,
    pub present: bool,
    pub disabled: bool,
    pub previous: Option<(PathBuf, PathBuf)>,
}

#[derive(Clone, Copy)]
pub(super) enum Owner<'a> {
    Current(Option<&'a Path>),
    // Only propose an edit. The caller must validate the previous receipt
    // and Skills before committing any part of the change.
    Transfer,
}

impl Harness {
    pub(super) fn configuration(
        self,
        target: &Target,
        owner: Owner<'_>,
        remove: bool,
    ) -> io::Result<Config> {
        let mut found = None;
        let mut preferred = None;
        for path in self.config_files(target) {
            let before = change::read(&path)?;
            let content = before.as_deref().unwrap_or_default();
            let mut edit = Edit {
                path: &path,
                executable: target.executable.to_str().ok_or_else(invalid)?,
                profile: target.profile.to_str().ok_or_else(invalid)?,
                owner,
                previous: None,
                remove,
            };
            let (present, disabled, text) = if self == Harness::Codex {
                edit.codex(content)?
            } else {
                edit.json(self, content)?
            };
            let after = if remove && !present {
                before.clone()
            } else {
                Some(text)
            };
            let exists = before.is_some() || target.opencode_file.as_ref() == Some(&path);
            let previous = edit.previous;
            let config = Config {
                change: Change {
                    path,
                    before,
                    after,
                },
                present,
                disabled,
                previous,
            };
            if present {
                if found.replace(config).is_some() {
                    return Err(conflict(&target.home));
                }
            } else if exists
                || preferred
                    .as_ref()
                    .is_none_or(|p: &Config| p.change.before.is_none())
            {
                preferred = Some(config);
            }
        }
        found.or(preferred).ok_or_else(invalid)
    }
}

struct Edit<'a> {
    path: &'a Path,
    executable: &'a str,
    profile: &'a str,
    owner: Owner<'a>,
    previous: Option<(PathBuf, PathBuf)>,
    remove: bool,
}

impl Edit<'_> {
    fn verify(&mut self, command: Option<&str>, args: &[&str]) -> io::Result<()> {
        let command = Path::new(command.ok_or_else(|| conflict(self.path))?);
        match self.owner {
            Owner::Current(Some(path)) if command == path && args == [PROFILE, self.profile] => {
                Ok(())
            }
            Owner::Transfer if args.len() == 2 && args[0] == PROFILE => {
                self.previous = Some((PathBuf::from(args[1]), command.to_owned()));
                Ok(())
            }
            _ => Err(conflict(self.path)),
        }
    }

    fn codex(&mut self, text: &str) -> io::Result<(bool, bool, String)> {
        let mut doc = text.parse::<DocumentMut>().map_err(|_| invalid())?;
        let servers = table(doc.as_table_mut(), "mcp_servers")?;
        let present = servers.contains_key(SERVER);
        let entry = table(servers, SERVER)?;
        let mut disabled = false;
        if present {
            if entry.contains_key("url") {
                return Err(conflict(self.path));
            }
            let args = entry
                .get("args")
                .and_then(Item::as_array)
                .and_then(|a| a.iter().map(|v| v.as_str()).collect::<Option<Vec<_>>>())
                .ok_or_else(|| conflict(self.path))?;
            self.verify(entry.get("command").and_then(Item::as_str), &args)?;
            disabled = entry
                .get("enabled")
                .map(|flag| flag.as_bool().ok_or_else(invalid))
                .transpose()?
                == Some(false);
        }
        if self.remove {
            servers.remove(SERVER);
        } else {
            if !present || self.previous.is_some() {
                entry.insert(
                    "args",
                    value([PROFILE, self.profile].into_iter().collect::<Array>()),
                );
            }
            if entry.get("command").and_then(Item::as_str) != Some(self.executable) {
                entry.insert("command", value(self.executable));
            }
        }
        Ok((present, disabled, doc.to_string()))
    }

    fn json(&mut self, client: Harness, text: &str) -> io::Result<(bool, bool, String)> {
        let open = client == Harness::OpenCode;
        let options = ParseOptions {
            allow_comments: open,
            allow_trailing_commas: open,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
            allow_bare_decimal_point_numbers: false,
            allow_non_finite_numbers: false,
            allow_extended_string_escapes: false,
        };
        let source = text.trim_start_matches('\u{feff}');
        let doc = CstRootNode::parse(source, &options).map_err(|_| invalid())?;
        if doc.value().is_some() && doc.object_value().is_none() {
            return Err(invalid());
        }
        let root = doc.object_value_or_create().ok_or_else(invalid)?;
        let mut servers = object(&root, if open { "mcp" } else { "mcpServers" })?;
        let mut nested = false;
        if open
            && let Some(inner) = field(&servers, "servers")?.and_then(|v| v.object_value())
            && field(&inner, "type")?.is_none()
        {
            if field(&servers, SERVER)?.is_none() {
                servers = inner;
                nested = true;
            } else if field(&inner, SERVER)?.is_some() {
                return Err(conflict(self.path));
            }
        }
        let prop = field(&servers, SERVER)?;
        let present = prop.is_some();
        let entry = object(&servers, SERVER)?;
        if present {
            let transport = field(&entry, "type")?
                .and_then(|v| v.value())
                .and_then(string);
            if field(&entry, "url")?.is_some()
                || transport.as_deref() != Some(if open { "local" } else { "stdio" })
            {
                return Err(conflict(self.path));
            }
            let command = field(&entry, "command")?
                .and_then(|v| v.value())
                .ok_or_else(invalid)?;
            if open {
                let parts = strings(command)?;
                let (first, args) = parts.split_first().ok_or_else(invalid)?;
                self.verify(
                    Some(first),
                    &args.iter().map(String::as_str).collect::<Vec<_>>(),
                )?;
            } else {
                let args = strings(
                    field(&entry, "args")?
                        .and_then(|v| v.value())
                        .ok_or_else(invalid)?,
                )?;
                self.verify(
                    string(command).as_deref(),
                    &args.iter().map(String::as_str).collect::<Vec<_>>(),
                )?;
            }
        }
        let disabled = flag(&entry, "enabled")? == Some(false)
            || flag(&entry, "disabled")? == Some(true)
            || (client == Harness::ClaudeCode
                && field(&root, "disabledMcpServers")?
                    .and_then(|v| v.value())
                    .map(strings)
                    .transpose()?
                    .is_some_and(|s| s.iter().any(|v| v == SERVER)));
        if self.remove {
            if let Some(prop) = prop {
                prop.remove();
            }
        } else {
            if !present {
                entry.append("type", if open { "local" } else { "stdio" }.into());
                if nested {
                    entry.append("codemode", false.into());
                }
                if !open {
                    entry.append("args", array(&[PROFILE, self.profile]));
                }
                if client == Harness::Pi {
                    entry.append("exposure", "direct".into());
                }
            }
            if !open && self.previous.is_some() {
                field(&entry, "args")?
                    .ok_or_else(invalid)?
                    .set_value(array(&[PROFILE, self.profile]));
            }
            if !matches!(self.owner, Owner::Current(Some(path)) if path == Path::new(self.executable))
                || !present
            {
                let command = if open {
                    array(&[self.executable, PROFILE, self.profile])
                } else {
                    self.executable.into()
                };
                if let Some(p) = field(&entry, "command")? {
                    p.set_value(command);
                } else {
                    entry.append("command", command);
                }
            }
        }
        let mut result = doc.to_string();
        if text.len() != source.len() {
            result.insert(0, '\u{feff}');
        }
        Ok((present, disabled, result))
    }
}

fn table<'a>(parent: &'a mut dyn TableLike, name: &str) -> io::Result<&'a mut dyn TableLike> {
    if !parent.contains_key(name) {
        let mut new = Table::new();
        new.set_implicit(name != SERVER);
        parent.insert(name, Item::Table(new));
    }
    parent
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(invalid)
}

fn field(obj: &CstObject, name: &str) -> io::Result<Option<CstObjectProp>> {
    let mut matches = obj
        .properties()
        .into_iter()
        .filter(|p| p.decoded_name().as_deref() == Some(name));
    let field = matches.next();
    if matches.next().is_some() {
        return Err(invalid());
    }
    Ok(field)
}

fn object(obj: &CstObject, name: &str) -> io::Result<CstObject> {
    match field(obj, name)? {
        Some(prop) => prop.object_value(),
        None => obj.object_value_or_create(name),
    }
    .ok_or_else(invalid)
}

fn flag(obj: &CstObject, name: &str) -> io::Result<Option<bool>> {
    field(obj, name)?
        .map(|p| {
            p.value()
                .and_then(|v| v.as_boolean_lit())
                .map(|v| v.value())
                .ok_or_else(invalid)
        })
        .transpose()
}

fn string(node: CstNode) -> Option<String> {
    node.as_string_lit()?.decoded_value().ok()
}

fn strings(node: CstNode) -> io::Result<Vec<String>> {
    node.as_array()
        .and_then(|arr| arr.elements().into_iter().map(string).collect())
        .ok_or_else(invalid)
}

fn array(values: &[&str]) -> CstInputValue {
    CstInputValue::Array(values.iter().map(|v| (*v).into()).collect())
}
