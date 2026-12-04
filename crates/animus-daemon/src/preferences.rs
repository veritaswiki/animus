//! Channel-isolated UI preferences persistence (`<profile>/preferences.json`, atomic `0600`)
//! and HTTP Control API handlers (`GET /api/v1/preferences`, `PATCH /api/v1/preferences`).
//!
//! Strictly obeys Animus dual-channel physical isolation:
//! - `dev` channel persists at `~/.animus-dev/preferences.json`
//! - `stable` channel persists at `~/.animus/preferences.json`

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use animus_core::fs_util::{ensure_private_dir, write_private_file};
use animus_protocol::daemon_api::{UiPreferences, UiPreferencesPatch};
use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::Json;
use chrono::{SecondsFormat, Utc};

use crate::error::DaemonError;
use crate::state::DaemonState;

/// Canonical filename for channel-isolated UI preferences inside `<profile_dir>`.
pub const PREFERENCES_FILENAME: &str = "preferences.json";

/// Resolves `<profile_dir>/preferences.json` for the active isolated channel profile.
pub fn preferences_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join(PREFERENCES_FILENAME)
}

/// Loads [`UiPreferences`] from `<profile_dir>/preferences.json`, returning [`UiPreferences::default`]
/// when the file does not yet exist or is empty.
pub fn load_preferences(profile_dir: &Path) -> Result<UiPreferences, DaemonError> {
    let path = preferences_path(profile_dir);
    if !path.exists() {
        return Ok(UiPreferences::default());
    }
    let raw = fs::read_to_string(&path)?;
    if raw.trim().is_empty() {
        return Ok(UiPreferences::default());
    }
    let prefs: UiPreferences = serde_json::from_str(&raw)?;
    Ok(prefs)
}

/// Atomically writes [`UiPreferences`] to `<profile_dir>/preferences.json` with strict `0600`
/// POSIX permissions inside a `0700` profile directory.
pub fn save_preferences(profile_dir: &Path, prefs: &UiPreferences) -> Result<(), DaemonError> {
    ensure_private_dir(profile_dir)?;
    let path = preferences_path(profile_dir);
    let rendered = format!("{}\n", serde_json::to_string_pretty(prefs)?);
    write_private_file(&path, &rendered)?;
    Ok(())
}

/// Atomically loads, merges a partial [`UiPreferencesPatch`], stamps `updatedAt`, and persists
/// to `<profile_dir>/preferences.json` (`0600`).
pub fn patch_preferences(
    profile_dir: &Path,
    patch: &UiPreferencesPatch,
) -> Result<UiPreferences, DaemonError> {
    let mut prefs = load_preferences(profile_dir)?;
    let updated_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    prefs.apply_patch(patch, updated_at);
    save_preferences(profile_dir, &prefs)?;
    Ok(prefs)
}

/// `GET /api/v1/preferences` — returns channel-isolated [`UiPreferences`] (or defaults if absent).
pub async fn get_preferences(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<UiPreferences>, DaemonError> {
    let _guard = state.preferences_store_lock.lock().await;
    let prefs = load_preferences(&state.spec.profile_dir)?;
    Ok(Json(prefs))
}

/// `PATCH /api/v1/preferences` — merges partial [`UiPreferencesPatch`] and atomically writes `0600`.
pub async fn patch_preferences_handler(
    State(state): State<Arc<DaemonState>>,
    payload: Result<Json<UiPreferencesPatch>, JsonRejection>,
) -> Result<Json<UiPreferences>, DaemonError> {
    let Json(patch) = payload.map_err(|err| {
        DaemonError::BadRequest(format!(
            "invalid UI preferences patch payload: {}",
            err.body_text()
        ))
    })?;
    let _guard = state.preferences_store_lock.lock().await;
    let updated = patch_preferences(&state.spec.profile_dir, &patch)?;
    Ok(Json(updated))
}

#[cfg(test)]
mod tests {
    use animus_protocol::daemon_api::{ThinkingDisplayMode, UiLanguage, UiThemeMode};
    use animus_protocol::{Channel, ChannelSpec};
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn load_returns_defaults_when_file_absent() {
        let tmp = tempdir().unwrap();
        let prefs = load_preferences(tmp.path()).unwrap();
        assert_eq!(prefs, UiPreferences::default());
        assert!(!preferences_path(tmp.path()).exists());
    }

    #[test]
    fn patch_persists_atomically_with_0600_and_merges_partial_fields() {
        let tmp = tempdir().unwrap();
        let first = patch_preferences(
            tmp.path(),
            &UiPreferencesPatch {
                language: Some(UiLanguage::ZhCn),
                thinking_display: Some(ThinkingDisplayMode::AlwaysExpand),
                theme: Some(UiThemeMode::Dark),
                inspector_visible: Some(false),
            },
        )
        .unwrap();
        assert_eq!(first.language, UiLanguage::ZhCn);
        assert_eq!(first.thinking_display, ThinkingDisplayMode::AlwaysExpand);
        assert_eq!(first.theme, UiThemeMode::Dark);
        assert!(!first.inspector_visible);
        assert!(first.updated_at.is_some());

        let file_path = preferences_path(tmp.path());
        assert!(file_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "preferences.json must be strictly 0600");
        }

        let second = patch_preferences(
            tmp.path(),
            &UiPreferencesPatch {
                language: Some(UiLanguage::En),
                thinking_display: None,
                theme: None,
                inspector_visible: None,
            },
        )
        .unwrap();
        assert_eq!(second.language, UiLanguage::En);
        assert_eq!(second.thinking_display, ThinkingDisplayMode::AlwaysExpand);
        assert_eq!(second.theme, UiThemeMode::Dark);
        assert!(!second.inspector_visible);

        let reloaded = load_preferences(tmp.path()).unwrap();
        assert_eq!(reloaded, second);
    }

    #[test]
    fn dev_and_stable_channels_store_preferences_in_isolated_profiles() {
        let home = tempdir().unwrap();
        let dev_spec = Channel::Dev.spec(home.path());
        let stable_spec = Channel::Stable.spec(home.path());
        assert_ne!(
            preferences_path(&dev_spec.profile_dir),
            preferences_path(&stable_spec.profile_dir)
        );
        assert!(preferences_path(&dev_spec.profile_dir)
            .display()
            .to_string()
            .ends_with(".animus-dev/preferences.json"));
        assert!(preferences_path(&stable_spec.profile_dir)
            .display()
            .to_string()
            .ends_with(".animus/preferences.json"));

        let _ = patch_preferences(
            &dev_spec.profile_dir,
            &UiPreferencesPatch {
                language: Some(UiLanguage::ZhCn),
                theme: Some(UiThemeMode::Dark),
                ..Default::default()
            },
        )
        .unwrap();

        let stable_prefs = load_preferences(&stable_spec.profile_dir).unwrap();
        assert_eq!(stable_prefs, UiPreferences::default());
        let dev_prefs = load_preferences(&dev_spec.profile_dir).unwrap();
        assert_eq!(dev_prefs.language, UiLanguage::ZhCn);
        assert_eq!(dev_prefs.theme, UiThemeMode::Dark);
        let _ = ChannelSpec::ensure_isolated(
            Channel::Dev,
            home.path(),
            dev_spec.profile_dir.display().to_string(),
        )
        .unwrap();
    }
}
