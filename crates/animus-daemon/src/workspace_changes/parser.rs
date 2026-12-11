use std::collections::BTreeMap;

use super::WorkspaceFileChange;

pub(super) const MAX_REPORTED_FILES: usize = 500;

pub(super) fn parse_porcelain_line(line: &str) -> Option<(String, &'static str)> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.len() < 4 || !line.is_char_boundary(2) || !line.is_char_boundary(3) {
        return None;
    }
    let xy = line.get(..2)?;
    let raw_path = line.get(3..)?.trim();
    if raw_path.is_empty() {
        return None;
    }
    let path_str = if (xy.contains('R') || xy.contains('C')) && raw_path.contains(" -> ") {
        raw_path.rsplit(" -> ").next().unwrap_or(raw_path).trim()
    } else {
        raw_path
    };
    let clean_path = path_str.trim_matches('"').trim().to_string();
    if clean_path.is_empty() {
        return None;
    }
    let status = if xy == "??" {
        "?"
    } else if xy.contains('D') {
        "D"
    } else if xy.contains('A') {
        "A"
    } else {
        "M"
    };
    Some((clean_path, status))
}

pub(super) fn merge_numstat(stats: &mut BTreeMap<String, (u32, u32)>, raw: &str) {
    for line in raw.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(add_raw), Some(del_raw), Some(path_raw)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = path_raw.trim().trim_matches('"').to_string();
        if path.is_empty() {
            continue;
        }
        let adds = add_raw.trim().parse::<u32>().unwrap_or(0);
        let dels = del_raw.trim().parse::<u32>().unwrap_or(0);
        let entry = stats.entry(path).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(adds);
        entry.1 = entry.1.saturating_add(dels);
    }
}

pub(super) fn build_workspace_changes(
    status_out: &str,
    unstaged_numstat: &str,
    staged_numstat: &str,
    max_files: usize,
) -> Vec<WorkspaceFileChange> {
    let mut stats: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    merge_numstat(&mut stats, unstaged_numstat);
    merge_numstat(&mut stats, staged_numstat);

    let mut files_map: BTreeMap<String, WorkspaceFileChange> = BTreeMap::new();
    for line in status_out.lines() {
        if let Some((path, status)) = parse_porcelain_line(line) {
            let (additions, deletions) = stats.get(&path).copied().unwrap_or((0, 0));
            files_map.insert(
                path.clone(),
                WorkspaceFileChange {
                    path,
                    status: status.to_string(),
                    additions,
                    deletions,
                },
            );
            if files_map.len() >= max_files {
                break;
            }
        }
    }
    files_map.into_values().collect()
}
