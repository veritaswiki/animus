#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use animus_protocol::security::{sha256_hex, truncate_utf8_bytes};
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::fs_util::{canonical_or_lexical, write_private_file};

pub const MAX_SKILL_FILE_BYTES: u64 = 512 * 1024;
const MAX_TRUST_GATE_BYTES: u64 = 256 * 1024;
const MAX_SCANNED_SKILLS: usize = 1024;

fn reject_symlink_path(path: &Path) -> Result<(), CoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("refusing symlink at '{}'", path.display()),
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(CoreError::Io(err)),
    }
}

fn read_regular_file_bounded(path: &Path, max_bytes: u64) -> Result<String, CoreError> {
    let link_meta = fs::symlink_metadata(path)?;
    if link_meta.file_type().is_symlink() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("refusing symlink at '{}'", path.display()),
        )));
    }
    if !link_meta.file_type().is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("path '{}' is not a regular file", path.display()),
        )));
    }
    let file = fs::File::open(path)?;
    let handle_meta = file.metadata()?;
    if !handle_meta.file_type().is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("path '{}' is not a regular file", path.display()),
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (handle_meta.dev(), handle_meta.ino()) != (link_meta.dev(), link_meta.ino()) {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("file identity changed while opening '{}'", path.display()),
            )));
        }
    }
    let mut buf = Vec::new();
    io::Read::take(file, max_bytes.saturating_add(1)).read_to_end(&mut buf)?;
    if (buf.len() as u64) > max_bytes {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "file '{}' exceeds maximum size of {} bytes",
                path.display(),
                max_bytes
            ),
        )));
    }
    String::from_utf8(buf).map_err(|err| {
        CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file '{}' is not valid UTF-8: {}", path.display(), err),
        ))
    })
}

#[derive(Debug, Clone)]
pub struct DirectoryTrustGate {
    store_path: PathBuf,
    trusted: BTreeSet<PathBuf>,
}

impl DirectoryTrustGate {
    pub fn load(store_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let store_path = store_path.as_ref().to_path_buf();
        let trusted = match fs::symlink_metadata(&store_path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => BTreeSet::new(),
            Ok(_) => {
                let raw = read_regular_file_bounded(&store_path, MAX_TRUST_GATE_BYTES)?;
                serde_json::from_str(&raw)?
            }
            Err(err) => return Err(CoreError::Io(err)),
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
        reject_symlink_path(&self.store_path)?;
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledSkillIndex {
    pub entries: Vec<SkillFrontMatter>,
    pub rendered: String,
    pub digest_sha256: String,
    pub byte_len: usize,
    pub truncated: bool,
}

pub fn compile_skill_index(skills: &[SkillFrontMatter], max_bytes: usize) -> CompiledSkillIndex {
    let mut ordered: BTreeMap<(&str, &Path), &SkillFrontMatter> = BTreeMap::new();
    for skill in skills {
        ordered.insert((skill.name.as_str(), skill.path.as_path()), skill);
    }

    let mut entries = Vec::with_capacity(ordered.len());
    let mut rendered = String::new();
    let mut truncated = false;

    for (_, skill) in ordered {
        let line = skill.format_index_line();
        let sep_len = usize::from(!rendered.is_empty());
        let needed = rendered
            .len()
            .saturating_add(sep_len)
            .saturating_add(line.len());
        if needed <= max_bytes {
            if sep_len > 0 {
                rendered.push('\n');
            }
            rendered.push_str(&line);
            entries.push(skill.clone());
        } else {
            let remaining = max_bytes.saturating_sub(rendered.len().saturating_add(sep_len));
            if remaining > 0 {
                let partial = truncate_utf8_bytes(&line, remaining);
                if !partial.is_empty() {
                    if sep_len > 0 {
                        rendered.push('\n');
                    }
                    rendered.push_str(partial);
                    entries.push(skill.clone());
                }
            }
            truncated = true;
            break;
        }
    }

    let byte_len = rendered.len();
    let digest_sha256 = sha256_hex(rendered.as_bytes());
    CompiledSkillIndex {
        entries,
        rendered,
        digest_sha256,
        byte_len,
        truncated,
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
    let raw = read_regular_file_bounded(path, MAX_SKILL_FILE_BYTES)?;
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
    if out.len() >= MAX_SCANNED_SKILLS {
        return Ok(());
    }
    let dir_canon = canonical_or_lexical(dir);
    if !dir_canon.starts_with(root_canon) || !visited.insert(dir_canon) {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        if out.len() >= MAX_SCANNED_SKILLS {
            break;
        }
        let path = entry?.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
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
            let Ok(raw) = read_regular_file_bounded(&path, MAX_SKILL_FILE_BYTES) else {
                continue;
            };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_gate_load_rejects_oversized_store() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store_path = dir.path().join("trust.json");
        let oversized = vec![b' '; (MAX_TRUST_GATE_BYTES as usize) + 1];
        fs::write(&store_path, oversized)?;
        let res = DirectoryTrustGate::load(&store_path);
        assert!(matches!(
            res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trust_gate_load_rejects_symlink_store() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("target.json");
        fs::write(&target, "[]")?;
        let link = dir.path().join("trust.json");
        std::os::unix::fs::symlink(&target, &link)?;
        let res = DirectoryTrustGate::load(&link);
        assert!(matches!(
            res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trust_gate_save_rejects_symlink_store() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("target.json");
        fs::write(&target, "[]")?;
        let link = dir.path().join("trust.json");
        let mut gate = DirectoryTrustGate::load(&link)?;
        std::os::unix::fs::symlink(&target, &link)?;
        let res = gate.trust(dir.path());
        assert!(matches!(
            res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[test]
    fn read_skill_section_rejects_oversized_file() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let skill_path = dir.path().join("SKILL.md");
        let mut content = String::from("# Usage\n");
        content.push_str(&"a".repeat((MAX_SKILL_FILE_BYTES as usize) + 1));
        fs::write(&skill_path, content)?;
        let res = read_skill_section(&skill_path, "Usage");
        assert!(matches!(
            res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn read_skill_section_rejects_symlink_file() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("real.md");
        fs::write(&target, "# Usage\nHello\n")?;
        let link = dir.path().join("SKILL.md");
        std::os::unix::fs::symlink(&target, &link)?;
        let res = read_skill_section(&link, "Usage");
        assert!(matches!(
            res,
            Err(CoreError::Io(ref err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn scan_trusted_skills_skips_symlink_skill_md() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let store_path = dir.path().join("trust.json");
        let skills_root = dir.path().join("skills");
        let valid_dir = skills_root.join("valid");
        let link_dir = skills_root.join("linked");
        fs::create_dir_all(&valid_dir)?;
        fs::create_dir_all(&link_dir)?;

        let valid_skill = valid_dir.join("SKILL.md");
        fs::write(
            &valid_skill,
            "---\nname: valid-skill\ndescription: A valid skill\n---\n# Usage\n",
        )?;

        let outside = dir.path().join("outside.md");
        fs::write(
            &outside,
            "---\nname: linked-skill\ndescription: Should be skipped\n---\n# Usage\n",
        )?;
        let symlink_skill = link_dir.join("SKILL.md");
        std::os::unix::fs::symlink(&outside, &symlink_skill)?;

        let mut gate = DirectoryTrustGate::load(&store_path)?;
        gate.trust(&skills_root)?;
        let scanned = scan_trusted_skills(&skills_root, &gate)?;
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].name, "valid-skill");
        Ok(())
    }
}
