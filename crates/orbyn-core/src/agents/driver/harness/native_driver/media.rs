//! Resolve only current-turn uploads. Paths and raw bytes never enter context or events.
use std::fs::OpenOptions;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use orbyn_contracts::{Attachment, ExpectedHarness};
use orbyn_harness::TurnImage;

use crate::agents::driver::RunSpec;
use crate::agents::driver::harness::connections::{HarnessModelSettings, ManagedProviderProfile};
use crate::error::{CoreError, Result};
use crate::store::Store;

const MIB: u64 = 1024 * 1024;

pub(super) fn accepts(profile: &ManagedProviderProfile, id: &str) -> bool {
    profile.allows_model(id)
        && image_input(
            &profile.normalized_route,
            id,
            profile.model_settings.get(id),
        )
}

fn image_input(route: &str, id: &str, settings: Option<&HarnessModelSettings>) -> bool {
    let direct = super::resolution::is_deepseek_origin(route);
    // https://api-docs.deepseek.com/quick_start/pricing/ lists the two retired aliases.
    if direct
        && !matches!(
            id,
            "deepseek-flash" | "deepseek-v4-flash" | "deepseek-v4-flash-vision-exp"
        )
    {
        return false;
    }
    let mut declared = direct;
    for list in settings
        .into_iter()
        .flat_map(|s| [&s.detected, &s.overrides])
        .flatten()
        .filter_map(|d| d.input_modalities.as_ref())
    {
        if !list.iter().any(|m| m == "image") || !list.iter().any(|m| m == "text") {
            return false;
        }
        declared = true;
    }
    declared
}

pub(super) fn check(
    spec: &RunSpec,
    selection: Option<(&ManagedProviderProfile, &str)>,
) -> Result<()> {
    if !spec.attachments.is_empty() && !selection.is_some_and(|(profile, id)| accepts(profile, id))
    {
        return Err(CoreError::Invalid(
            "Choose a model that accepts images or remove the attachments.".into(),
        ));
    }
    Ok(())
}

pub(super) async fn load(store: &Store, spec: &RunSpec) -> Result<Vec<TurnImage>> {
    let stored = store.list_attachments(&spec.thread_id)?;
    let paths = spec.attachments.clone();
    tokio::task::spawn_blocking(move || resolve(&paths, &stored))
        .await
        .map_err(|_| invalid())?
}

fn destination(profile: &ManagedProviderProfile, model: &str) -> ExpectedHarness {
    ExpectedHarness {
        profile_id: profile.profile_id.clone(),
        model_id: model.to_owned(),
        revision: profile.revision,
        probe_generation: profile.probe_generation.clone(),
    }
}

/// Check against the managed profile actually pinned by the driver. The queued
/// message may have waited through a restart or an account change.
pub(super) fn check_binding(
    store: &Store,
    spec: &RunSpec,
    profile: &ManagedProviderProfile,
    model: &str,
) -> Result<()> {
    if spec.attachments.is_empty() {
        return Ok(());
    }
    let stored = store.list_attachments(&spec.thread_id)?;
    let ids = spec
        .attachments
        .iter()
        .map(|path| {
            stored
                .iter()
                .find(|(_, saved)| Path::new(saved) == path.as_path())
                .map(|(a, _)| a.id.clone())
                .ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>>>()?;
    store.check_image_destination(&spec.thread_id, &ids, Some(&destination(profile, model)))
}

impl crate::app::Core {
    /// Run before saving the picker or accepting a send or queue entry. Dispatch
    /// repeats validation because uploads and profile permissions can change.
    pub async fn check_turn_with_uploads(
        &self,
        thread: &orbyn_contracts::Thread,
        changes: &orbyn_contracts::ModelSelection,
        ids: &[String],
        expected: Option<&ExpectedHarness>,
    ) -> Result<()> {
        use crate::agents::selection;
        self.check_turn_for(thread, changes).await?;
        if ids.is_empty() || thread.engine != selection::HARNESS {
            if expected.is_some() {
                return Err(CoreError::Invalid(
                    "Choose a Harness conversation and attach an image.".into(),
                ));
            }
            self.store.check_image_destination(&thread.id, ids, None)?;
            return Ok(());
        }
        if ids.len() > 4 {
            return Err(CoreError::Invalid(
                "Attach up to four images per turn.".into(),
            ));
        }
        let stored = self.store.list_attachments(&thread.id)?;
        let paths = ids
            .iter()
            .map(|id| {
                stored
                    .iter()
                    .find(|(a, _)| a.id == *id)
                    .map(|(_, path)| PathBuf::from(path))
                    .ok_or_else(invalid)
            })
            .collect::<Result<Vec<_>>>()?;
        tokio::task::spawn_blocking(move || resolve(&paths, &stored).map(drop))
            .await
            .map_err(|_| invalid())??;
        let current = self.store.thread(&thread.id)?;
        if current.engine != thread.engine
            || current.model != thread.model
            || current.project_id != thread.project_id
        {
            return Err(CoreError::Invalid(
                "The thread changed. Check the model and send again.".into(),
            ));
        }
        let wanted =
            selection::merged_for(&thread.engine, &selection::of_thread(&current), changes);
        let resume = self.store.engine_session(&thread.id)?;
        let (profile, model) = super::routing::chat_selection(
            &self.harness_connections,
            &thread.project_id,
            wanted.model.as_deref(),
            resume.as_deref(),
        )
        .ok_or_else(|| {
            CoreError::Invalid("Reconnect Harness or choose an available image model.".into())
        })?;
        let selected = destination(&profile, &model);
        if expected.is_some_and(|binding| binding != &selected) {
            return Err(CoreError::Stale(
                "The image destination changed. Review the conversation again.".into(),
            ));
        }
        self.store
            .check_image_destination(&current.id, ids, Some(&selected))?;
        super::managed_turn(
            &profile,
            &model,
            selection::harness_effort(wanted.effort.as_deref(), &wanted.options),
        )?;
        if !accepts(&profile, &model) {
            return Err(CoreError::Invalid(
                "Choose a model that accepts images or remove the attachments.".into(),
            ));
        }
        Ok(())
    }
}

fn invalid() -> CoreError {
    CoreError::Invalid(
        "Remove and reattach a valid PNG, JPEG or WebP image up to 10 MiB and 16 megapixels."
            .into(),
    )
}

fn resolve(paths: &[PathBuf], stored: &[(Attachment, String)]) -> Result<Vec<TurnImage>> {
    let mut total = 0;
    if paths.len() > 4 {
        return Err(CoreError::Invalid(
            "Attach up to four images per turn.".into(),
        ));
    }
    paths
        .iter()
        .map(|path| {
            let (attachment, _) = stored
                .iter()
                .find(|(_, saved)| Path::new(saved) == path.as_path())
                .ok_or_else(invalid)?;
            if attachment.size == 0 || attachment.size > 10 * MIB {
                return Err(invalid());
            }
            total += attachment.size.div_ceil(3) * 4;
            // Exactly 20 MiB after base64 expansion, accounting for each part's padding.
            if total > 20 * MIB {
                return Err(CoreError::Invalid(
                    "Reduce the combined image size to 15 MiB.".into(),
                ));
            }
            read_image(path, attachment)
        })
        .collect()
}

fn read_image(path: &Path, attachment: &Attachment) -> Result<TurnImage> {
    let format = match attachment.mime.as_str() {
        "image/png" => image::ImageFormat::Png,
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/webp" => image::ImageFormat::WebP,
        _ => return Err(invalid()),
    };
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|_| invalid())?;
    let metadata = file.metadata().map_err(|_| invalid())?;
    if !metadata.is_file() || metadata.len() != attachment.size {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid());
        }
    }
    let mut bytes = Vec::new();
    file.take(attachment.size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() as u64 != attachment.size || image::guess_format(&bytes).ok() != Some(format) {
        return Err(invalid());
    }
    let (w, h) = image::ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| invalid())?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > 16_000_000 {
        return Err(invalid());
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * MIB);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| invalid())?;
    if (decoded.width(), decoded.height()) != (w, h) {
        return Err(invalid());
    }
    TurnImage::from_decoded_bytes(bytes, w, h).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use orbyn_harness::HarnessModelDetails;

    #[test]
    fn image_support_requires_a_declaration_and_respects_refusals() {
        let details = |types: &[&str]| HarnessModelDetails {
            id: "flash".into(),
            input_modalities: Some(types.iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        };
        fn accepts(settings: Option<&HarnessModelSettings>) -> bool {
            image_input("https://gateway.example/v1", "flash", settings)
        }
        assert!(!accepts(None));
        let mut settings = HarnessModelSettings::default();
        assert!(!accepts(Some(&settings)));
        settings.overrides = Some(details(&["text", "image"]));
        assert!(accepts(Some(&settings)));
        settings.detected = Some(details(&["text"]));
        assert!(!accepts(Some(&settings)));
        std::mem::swap(&mut settings.detected, &mut settings.overrides);
        assert!(!accepts(Some(&settings)));
    }

    #[test]
    fn flash_image_defaults_are_exact_and_never_override_a_refusal() {
        let direct = "https://api.deepseek.com/v1/responses";
        for id in [
            "deepseek-flash",
            "deepseek-v4-flash",
            "deepseek-v4-flash-vision-exp",
        ] {
            assert!(image_input(direct, id, None));
            assert!(!image_input(
                "https://api.deepseek.com.example/v1",
                id,
                None
            ));
            assert!(!image_input("http://api.deepseek.com/v1", id, None));
        }
        let mut settings = HarnessModelSettings {
            overrides: Some(HarnessModelDetails {
                id: "deepseek-flash".into(),
                input_modalities: Some(vec!["text".into()]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!image_input(direct, "deepseek-flash", Some(&settings)));
        settings.overrides.as_mut().unwrap().input_modalities =
            Some(vec!["text".into(), "image".into()]);
        assert!(!image_input(direct, "deepseek-v4-pro", Some(&settings)));
        assert!(!image_input(
            direct,
            "deepseek-flash-custom",
            Some(&settings)
        ));
        assert!(image_input(
            "https://gateway.example/v1",
            "deepseek-flash",
            Some(&settings)
        ));
    }

    #[test]
    fn only_current_authorized_and_decodable_uploads_reach_the_turn() {
        let dir = TempDir::new();
        let path = dir.path().join("test.png");
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(4, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        std::fs::write(&path, &bytes).unwrap();
        let attachment = Attachment {
            id: "a".into(),
            thread_id: "t".into(),
            name: "test.png".into(),
            mime: "image/png".into(),
            size: bytes.len() as u64,
            created_at: String::new(),
            source: None,
        };
        let mut uploads = vec![(attachment, path.to_string_lossy().into_owned())];
        let paths = std::slice::from_ref(&path);
        let images = resolve(paths, &uploads).unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].media_type(), "image/png");
        assert_eq!(images[0].dimensions(), Some((4, 2)));
        assert_eq!(images[0].byte_len(), bytes.len());
        assert!(resolve(paths, &[]).is_err());
        assert!(resolve(&[dir.path().join("other.png")], &uploads).is_err());
        assert!(resolve(&vec![path.clone(); 5], &uploads).is_err());
        uploads[0].0.mime = "image/jpeg".into();
        assert!(resolve(paths, &uploads).is_err());
        uploads[0].0.mime = "image/png".into();
        uploads[0].0.size = 10 * MIB + 1;
        assert!(resolve(paths, &uploads).is_err());
        uploads[0].0.size = 8;
        std::fs::write(&path, &bytes[..8]).unwrap();
        assert!(resolve(paths, &uploads).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(resolve(paths, &uploads).is_err());
        #[cfg(unix)]
        {
            let target = dir.path().join("target.png");
            std::fs::write(&target, &bytes).unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            uploads[0].0.size = bytes.len() as u64;
            assert!(resolve(paths, &uploads).is_err());
        }
    }
}
