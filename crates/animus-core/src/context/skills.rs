#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::{canonical_or_lexical, write_private_file};

pub const MAX_SKILL_FILE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone)]
pub struct DirectoryTrustGate {
    store_path: PathBuf,
    trusted: BTreeSet<PathBuf>,
}

impl DirectoryTrustGate {
    pub fn load(store_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let store_path = store_path.as_ref().to_path_buf();
        let trusted = if store_path.exists() {
            let raw = fs::read_to_string(&store_path)?;
            serde_json::from_str(&raw)?
        } else {
            BTreeSet::new()
        };
        Ok(Self {
            store_path,
            trusted,
        })
    }

    pub fn trust(&mut self, dir: impl AsRef<Path>) -> Result<PathBuf, CoreError> {
        let canon = canonical_or_lexical(dir.as_ref());
        self.trusted.insert(canon.clone());
        self.save()?;
        Ok(canon)
    }

    pub fn revoke(&mut self, dir: impl AsRef<Path>) -> Result<bool, CoreError> {
        let canon = canonical_or_lexical(dir.as_ref());
        let removed = self.trusted.remove(&canon);
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn is_trusted(&self, dir: impl AsRef<Path>) -> bool {
        let canon = canonical_or_lexical(dir.as_ref());
        self.trusted
            .iter()
            .any(|t| canon == *t || canon.starts_with(t))
    }

    pub fn require_trusted(&self, dir: impl AsRef<Path>) -> Result<(), CoreError> {
        if self.is_trusted(dir.as_ref()) {
            Ok(())
        } else {
            Err(CoreError::UntrustedDirectory {
                path: dir.as_ref().display().to_string(),
            })
        }
    }

    fn save(&self) -> Result<(), CoreError> {
        let json = serde_json::to_string_pretty(&self.trusted)?;
        write_private_file(&self.store_path, &json)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFrontMatter {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub path: PathBuf,
}

impl SkillFrontMatter {
    pub fn format_index_line(&self) -> String {
        format!(
            "- {}: {} [path: {}]",
            self.name,
            self.description,
            self.path.display()
        )
    }
}

pub fn parse_skill_front_matter(raw: &str, path: impl AsRef<Path>) -> Option<SkillFrontMatter> {
    let mut lines = raw.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }

    let mut name = None;
    let mut description = None;
    let mut version = None;
    let mut triggers = Vec::new();
    let mut tags = Vec::new();
    let mut active_list: Option<&str> = None;

    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            let clean = unquote_yaml(item.trim());
            match active_list {
                Some("triggers") => triggers.push(clean),
                Some("tags") => tags.push(clean),
                _ => {}
            }
            continue;
        }
        active_list = None;
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "name" => name = Some(unquote_yaml(val)),
                "description" => description = Some(unquote_yaml(val)),
                "version" => version = Some(unquote_yaml(val)),
                "triggers" => {
                    if val.is_empty() {
                        active_list = Some("triggers");
                    } else {
                        triggers.extend(parse_inline_yaml_list(val));
                    }
                }
                "tags" => {
                    if val.is_empty() {
                        active_list = Some("tags");
                    } else {
                        tags.extend(parse_inline_yaml_list(val));
                    }
                }
                _ => {}
            }
        }
    }

    let name = name.filter(|s| !s.is_empty())?;
    let description = description.filter(|s| !s.is_empty())?;
    Some(SkillFrontMatter {
        name,
        description,
        triggers,
        tags,
        version,
        path: path.as_ref().to_path_buf(),
    })
}

pub fn scan_trusted_skills(
    skills_dir: impl AsRef<Path>,
    trust_gate: &DirectoryTrustGate,
) -> Result<Vec<SkillFrontMatter>, CoreError> {
    let dir = skills_dir.as_ref();
    trust_gate.require_trusted(dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let root_canon = canonical_or_lexical(dir);
    let mut found = Vec::new();
    let mut visited = HashSet::new();
    collect_skill_files(dir, &root_canon, &mut visited, &mut found)?;
    found.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    Ok(found)
}

pub fn read_skill_section(
    skill_path: impl AsRef<Path>,
    heading: &str,
) -> Result<Option<String>, CoreError> {
    let path = skill_path.as_ref();
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("skill path '{}' is not a regular file", path.display()),
        )));
    }
    if meta.len() > MAX_SKILL_FILE_BYTES {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "skill file '{}' exceeds maximum size of {} bytes",
                path.display(),
                MAX_SKILL_FILE_BYTES
            ),
        )));
    }
    let raw = fs::read_to_string(path)?;
    let target = heading.trim().to_ascii_lowercase();
    let mut capturing = false;
    let mut section_level = 0usize;
    let mut buf = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            let level = trimmed.bytes().take_while(|&b| b == b'#').count();
            let title = trimmed
                .get(level..)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if capturing && level <= section_level {
                break;
            }
            if !capturing && title == target {
                capturing = true;
                section_level = level;
                buf.push(line);
                continue;
            }
        }
        if capturing {
            buf.push(line);
        }
    }

    if buf.is_empty() {
        Ok(None)
    } else {
        Ok(Some(buf.join("\n")))
    }
}

fn collect_skill_files(
    dir: &Path,
    root_canon: &Path,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<SkillFrontMatter>,
) -> Result<(), CoreError> {
    let dir_canon = canonical_or_lexical(dir);
    if !dir_canon.starts_with(root_canon) || !visited.insert(dir_canon) {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let target_canon = canonical_or_lexical(&path);
        if !target_canon.starts_with(root_canon) {
            continue;
        }
        if meta.is_dir() {
            collect_skill_files(&path, root_canon, visited, out)?;
        } else if meta.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "SKILL.md")
        {
            if meta.len() > MAX_SKILL_FILE_BYTES {
                continue;
            }
            let raw = fs::read_to_string(&path)?;
            if let Some(fm) = parse_skill_front_matter(&raw, &path) {
                out.push(fm);
            }
        }
    }
    Ok(())
}

fn unquote_yaml(raw: &str) -> String {
    let s = raw.trim();
    if let Some(inner) = s
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            s.strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
    {
        return inner.to_string();
    }
    s.to_string()
}

fn parse_inline_yaml_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .map(unquote_yaml)
        .filter(|s| !s.is_empty())
        .collect()
}
