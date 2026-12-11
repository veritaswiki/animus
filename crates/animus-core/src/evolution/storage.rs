use std::fs;
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::error::CoreError;
use crate::fs_util::write_private_file;

use super::types::{ProposalRecord, ProposalStatus};

pub(crate) const MAX_PROPOSAL_ID_BYTES: usize = 128;
pub(crate) const MAX_PROPOSAL_FILE_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_PROPOSALS_LIST: usize = 2048;
const MAX_DIR_ENTRIES_SCANNED: usize = MAX_PROPOSALS_LIST * 4;

fn io_err(kind: io::ErrorKind, msg: String) -> CoreError {
    CoreError::Io(io::Error::new(kind, msg))
}

pub(crate) fn validate_proposal_id(proposal_id: &str) -> Result<(), CoreError> {
    let err = if proposal_id.is_empty() {
        "proposal_id must not be empty".to_string()
    } else if proposal_id.len() > MAX_PROPOSAL_ID_BYTES {
        format!("proposal_id exceeds maximum length of {MAX_PROPOSAL_ID_BYTES} bytes")
    } else if proposal_id == "." || proposal_id.contains("..") {
        "proposal_id must not contain path traversal segments".to_string()
    } else if proposal_id.contains(['/', '\\']) {
        "proposal_id must not contain path separators".to_string()
    } else if !proposal_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        "proposal_id must contain only ASCII [A-Za-z0-9._-] characters".to_string()
    } else {
        return Ok(());
    };
    Err(CoreError::ValidationFailed(vec![err]))
}

pub(crate) fn read_bounded_proposal_file(path: &Path) -> Result<String, CoreError> {
    let non_regular = || {
        io_err(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to read non-regular proposal file '{}'",
                path.display()
            ),
        )
    };
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Err(non_regular());
    }
    let file = fs::File::open(path)?;
    let handle = file.metadata()?;
    #[cfg(unix)]
    let same = meta.dev() == handle.dev() && meta.ino() == handle.ino();
    #[cfg(not(unix))]
    let same = true;
    if !handle.file_type().is_file() || !same {
        return Err(non_regular());
    }
    let mut buf = Vec::new();
    file.take((MAX_PROPOSAL_FILE_BYTES as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_PROPOSAL_FILE_BYTES {
        return Err(io_err(
            io::ErrorKind::InvalidData,
            format!(
                "proposal file '{}' exceeds maximum size of {MAX_PROPOSAL_FILE_BYTES} bytes",
                path.display()
            ),
        ));
    }
    String::from_utf8(buf).map_err(|e| CoreError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))
}

pub(crate) fn save_proposal(root: &Path, rec: &ProposalRecord) -> Result<(), CoreError> {
    validate_proposal_id(&rec.proposal.proposal_id)?;
    let path = root
        .join("proposals")
        .join(format!("{}.json", rec.proposal.proposal_id));
    write_private_file(&path, &serde_json::to_string_pretty(rec)?)
}

pub(crate) fn load_proposal(root: &Path, proposal_id: &str) -> Result<ProposalRecord, CoreError> {
    validate_proposal_id(proposal_id)?;
    let path = root.join("proposals").join(format!("{proposal_id}.json"));
    let raw = read_bounded_proposal_file(&path).map_err(|err| match err {
        CoreError::Io(io) if io.kind() == io::ErrorKind::NotFound => {
            CoreError::ProposalNotFound(proposal_id.to_string())
        }
        other => other,
    })?;
    Ok(serde_json::from_str(&raw)?)
}

pub(crate) fn list_proposals(
    root: &Path,
    filter: Option<ProposalStatus>,
) -> Result<Vec<ProposalRecord>, CoreError> {
    let dir = root.join("proposals");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let (mut records, mut scanned) = (Vec::new(), 0usize);
    for entry in fs::read_dir(dir)?.take(MAX_DIR_ENTRIES_SCANNED) {
        if records.len() >= MAX_PROPOSALS_LIST || scanned >= MAX_PROPOSALS_LIST {
            break;
        }
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path.extension().and_then(|e| e.to_str()) != Some("json")
        {
            continue;
        }
        scanned += 1;
        let rec: ProposalRecord = serde_json::from_str(&read_bounded_proposal_file(&path)?)?;
        if filter.is_none() || filter == Some(rec.status) {
            records.push(rec);
        }
    }
    records.sort_by_key(|a| std::cmp::Reverse(a.proposal.created_at));
    Ok(records)
}
