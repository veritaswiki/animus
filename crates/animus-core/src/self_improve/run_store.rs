use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use animus_protocol::SelfPrRun;
use serde::{Deserialize, Serialize};

use super::SELF_PR_RUNS_FILENAME;
use crate::error::CoreError;
use crate::fs_util::{ensure_private_dir, write_private_file};

const MAX_SELF_PR_RUNS_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelfPrRunsFile {
    version: u32,
    #[serde(default)]
    runs: Vec<SelfPrRun>,
}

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

fn read_regular_file_bounded(path: &Path, max_bytes: usize) -> Result<Option<String>, CoreError> {
    let link_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CoreError::Io(err)),
    };
    if link_meta.file_type().is_symlink() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("refusing symlink at '{}'", path.display()),
        )));
    }
    if !link_meta.file_type().is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("refusing non-regular file at '{}'", path.display()),
        )));
    }
    let file = fs::File::open(path)?;
    let handle_meta = file.metadata()?;
    if !handle_meta.file_type().is_file() {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("refusing non-regular file at '{}'", path.display()),
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (handle_meta.dev(), handle_meta.ino()) != (link_meta.dev(), link_meta.ino()) {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("file '{}' changed between stat and open", path.display()),
            )));
        }
    }
    let mut buf = Vec::new();
    io::Read::take(file, (max_bytes as u64).saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "file '{}' exceeds maximum allowed size of {} bytes",
                path.display(),
                max_bytes
            ),
        )));
    }
    let text = String::from_utf8(buf).map_err(|err| {
        CoreError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid UTF-8 in '{}': {err}", path.display()),
        ))
    })?;
    Ok(Some(text))
}

#[derive(Debug, Clone)]
pub struct SelfPrRunStore {
    path: PathBuf,
    runs: Vec<SelfPrRun>,
}

impl SelfPrRunStore {
    pub fn open(evolution_dir: impl AsRef<Path>) -> Result<Self, CoreError> {
        let dir = evolution_dir.as_ref();
        reject_symlink_path(dir)?;
        ensure_private_dir(dir)?;
        let path = dir.join(SELF_PR_RUNS_FILENAME);
        let runs = match read_regular_file_bounded(&path, MAX_SELF_PR_RUNS_BYTES)? {
            Some(raw) if !raw.trim().is_empty() => {
                if let Ok(file) = serde_json::from_str::<SelfPrRunsFile>(&raw) {
                    file.runs
                } else {
                    serde_json::from_str::<Vec<SelfPrRun>>(&raw)?
                }
            }
            _ => Vec::new(),
        };
        Ok(Self { path, runs })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list_runs(&self) -> Vec<SelfPrRun> {
        let mut out = self.runs.clone();
        out.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.run_id.cmp(&a.run_id))
        });
        out
    }

    pub fn get_run(&self, run_id: &str) -> Option<&SelfPrRun> {
        self.runs.iter().find(|r| r.run_id == run_id)
    }

    pub fn upsert_run(&mut self, run: SelfPrRun) -> Result<(), CoreError> {
        if let Some(existing) = self.runs.iter_mut().find(|r| r.run_id == run.run_id) {
            *existing = run;
        } else {
            self.runs.push(run);
        }
        self.save()
    }

    pub fn save(&self) -> Result<(), CoreError> {
        reject_symlink_path(&self.path)?;
        let payload = SelfPrRunsFile {
            version: 1,
            runs: self.runs.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)?;
        write_private_file(&self.path, &json)
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn assert_invalid_data(res: Result<impl std::fmt::Debug, CoreError>) {
        let err = res.expect_err("expected InvalidData error");
        match err {
            CoreError::Io(io_err) => assert_eq!(io_err.kind(), io::ErrorKind::InvalidData),
            other => panic!("expected CoreError::Io(InvalidData), got {other:?}"),
        }
    }

    #[test]
    fn open_missing_runs_file_returns_empty_store() {
        let tmp = tempdir().unwrap();
        let evolution_dir = tmp.path().join("evolution");
        let store = SelfPrRunStore::open(&evolution_dir).unwrap();
        assert!(store.list_runs().is_empty());
        assert_eq!(store.path(), evolution_dir.join(SELF_PR_RUNS_FILENAME));
    }

    #[test]
    fn open_rejects_oversized_runs_file() {
        let tmp = tempdir().unwrap();
        let evolution_dir = tmp.path().join("evolution");
        fs::create_dir_all(&evolution_dir).unwrap();
        let runs_path = evolution_dir.join(SELF_PR_RUNS_FILENAME);
        let oversized = vec![b' '; MAX_SELF_PR_RUNS_BYTES + 1];
        fs::write(&runs_path, oversized).unwrap();

        assert_invalid_data(SelfPrRunStore::open(&evolution_dir));
    }

    #[cfg(unix)]
    #[test]
    fn open_rejects_symlinked_runs_file_valid_and_dangling() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let valid_dir = tmp.path().join("evo-valid");
        fs::create_dir_all(&valid_dir).unwrap();
        let target_file = tmp.path().join("target.json");
        fs::write(&target_file, r#"{"version":1,"runs":[]}"#).unwrap();
        symlink(&target_file, valid_dir.join(SELF_PR_RUNS_FILENAME)).unwrap();
        assert_invalid_data(SelfPrRunStore::open(&valid_dir));

        let dangling_dir = tmp.path().join("evo-dangling");
        fs::create_dir_all(&dangling_dir).unwrap();
        symlink(
            tmp.path().join("does-not-exist.json"),
            dangling_dir.join(SELF_PR_RUNS_FILENAME),
        )
        .unwrap();
        assert_invalid_data(SelfPrRunStore::open(&dangling_dir));
    }

    #[cfg(unix)]
    #[test]
    fn open_rejects_symlinked_evolution_dir() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let real_dir = tmp.path().join("real-evo");
        fs::create_dir_all(&real_dir).unwrap();
        let link_dir = tmp.path().join("link-evo");
        symlink(&real_dir, &link_dir).unwrap();
        assert_invalid_data(SelfPrRunStore::open(&link_dir));

        let dangling_link_dir = tmp.path().join("dangling-evo");
        symlink(tmp.path().join("missing-dir"), &dangling_link_dir).unwrap();
        assert_invalid_data(SelfPrRunStore::open(&dangling_link_dir));
    }

    #[cfg(unix)]
    #[test]
    fn save_rejects_symlinked_runs_file() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().unwrap();
        let evolution_dir = tmp.path().join("evolution");
        let store = SelfPrRunStore::open(&evolution_dir).unwrap();
        let target_file = tmp.path().join("escape.json");
        fs::write(&target_file, "{}").unwrap();
        symlink(&target_file, store.path()).unwrap();

        assert_invalid_data(store.save());
    }
}
