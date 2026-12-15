//! The `visual_compare` check kind (decision D3, 29 Nov 2026): the key's `serve` command serves a loopback page, the desktop
//! browser captures it at 1280x800, and the capture is compared with a baseline PNG that is a protected file of the repository.
//!
//! A pixel differs when any channel is more than [`CHANNEL`] (of 255) away from the baseline's. The check passes when at most
//! `tolerance_permille` thousandths of the pixels differ: the default is 1 (0.1%) and a key can only tighten it. A capture of
//! another size than the baseline fails. A missing or unreadable baseline is an error: this check never creates one. The
//! capture and a diff image are kept in the run's evidence folder for the person only.

use std::time::{Duration, Instant};

use image::{ImageFormat, Rgba, RgbaImage};
use orbyn_contracts::{CheckOutcome, DEFAULT_TOLERANCE_PERMILLE, VisualParams};

use crate::crew::browser::{
    HostFailure, MAX_IMAGE_BYTES, PageHost, PageRequest, VIEWPORT, unobserved,
};
use crate::crew::checks::{Ran, Site, ran};
use crate::crew::evidence_files::{Role, keep};
use crate::crew::preview::Served;

/// The per-channel distance, out of 255, above which a pixel counts as different.
const CHANNEL: u8 = 8;

pub(in crate::crew) async fn visual(
    check_id: &str,
    params: &VisualParams,
    page: &PageHost,
    site: &Site<'_>,
    description: String,
    started: Instant,
) -> Ran {
    let baseline = match read_baseline(site, params) {
        Ok(image) => image,
        Err(reason) => return unobserved(description, &reason, started),
    };
    let mut served = match Served::start(&params.serve, site) {
        Ok(served) => served,
        Err(reason) => return unobserved(description, &reason, started),
    };
    let result = compare(
        check_id,
        params,
        page,
        site,
        &mut served,
        &baseline,
        &description,
        started,
    )
    .await;
    served.finish(result, description, started).await
}

fn read_baseline(site: &Site<'_>, params: &VisualParams) -> Result<RgbaImage, String> {
    let path = site.worktree.join(params.baseline.as_str());
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|_| format!("The baseline {} cannot be read.", params.baseline.as_str()))?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES as u64 {
        return Err(format!(
            "The baseline {} is not a regular PNG file within the size limit.",
            params.baseline.as_str()
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|_| format!("The baseline {} cannot be read.", params.baseline.as_str()))?;
    decode(&bytes).map_err(|_| format!("The baseline {} is not a PNG.", params.baseline.as_str()))
}

fn decode(bytes: &[u8]) -> Result<RgbaImage, image::ImageError> {
    image::load_from_memory_with_format(bytes, ImageFormat::Png).map(|image| image.to_rgba8())
}

#[allow(clippy::too_many_arguments)]
async fn compare(
    _check_id: &str,
    params: &VisualParams,
    page: &PageHost,
    site: &Site<'_>,
    served: &mut Served,
    baseline: &RgbaImage,
    description: &str,
    started: Instant,
) -> Result<Ran, String> {
    let url = params.url.as_str();
    served.ready(url, site).await?;
    let allowed = site.deadline.saturating_duration_since(Instant::now());
    if allowed.is_zero() {
        return Err("The task's time budget ran out before the page could be captured.".into());
    }
    let request = PageRequest {
        url: url.to_owned(),
        viewport: VIEWPORT,
        screenshot: true,
        allowed,
        settle: Duration::ZERO,
        metrics: false,
        probe: None,
    };
    let report = match tokio::time::timeout(allowed, page.host.page(request)).await {
        Ok(Ok(report)) => report,
        Ok(Err(HostFailure(why))) => {
            return Ok(unobserved(
                description.to_owned(),
                "The browser could not load the page.",
                started,
            )
            .with_log(why));
        }
        Err(_) => return Err("The browser ran out of time and was stopped.".into()),
    };
    if !(200..300).contains(&report.status) {
        return Err(format!("The page answered {}.", report.status));
    }
    let png = report
        .png
        .filter(|png| !png.is_empty() && png.len() <= MAX_IMAGE_BYTES)
        .ok_or("The browser returned no usable image.")?;
    let actual = decode(&png).map_err(|_| "The browser's image was not a PNG.".to_owned())?;
    let mut artifacts = vec![keep(&page.evidence, &png, Role::Capture)?];
    let tolerance = params
        .tolerance_permille
        .unwrap_or(DEFAULT_TOLERANCE_PERMILLE);
    let name = params.frame.as_str();
    if actual.dimensions() != baseline.dimensions() {
        let mut done = ran(
            CheckOutcome::Fail,
            description.to_owned(),
            format!(
                "{name}: the capture is {}x{} and the baseline is {}x{}.",
                actual.width(),
                actual.height(),
                baseline.width(),
                baseline.height()
            ),
            started,
        );
        done.artifacts = artifacts;
        done.names.push(format!("frame: {name}"));
        done.reason = Some("The capture is not the size of the baseline.".into());
        return Ok(done);
    }
    let (differing, diff) = diff(baseline, &actual);
    let total = u64::from(baseline.width()) * u64::from(baseline.height());
    let mut out = std::io::Cursor::new(Vec::new());
    let mut difference_kept = false;
    if differing > 0
        && diff.write_to(&mut out, ImageFormat::Png).is_ok()
        && let Ok(artifact) = keep(&page.evidence, out.get_ref(), Role::Difference)
    {
        artifacts.push(artifact);
        difference_kept = true;
    }
    // differing / total <= tolerance / 1000, in integers.
    let within = u128::from(differing) * 1000 <= u128::from(tolerance) * u128::from(total);
    let evidence_note = if difference_kept {
        "The capture and the difference are kept in the run's evidence for the person."
    } else if differing > 0 {
        "The capture is kept in the run's evidence for the person; the difference image could not be kept."
    } else {
        "The capture is kept in the run's evidence for the person."
    };
    let log = format!(
        "{name}: {differing} of {total} pixels differ (per-channel distance over {CHANNEL}/255); the tolerance is {tolerance} per thousand. {evidence_note}"
    );
    // The runner holds the baseline as a repository file, not as a stored artifact, so it has no artifact hash to name.
    let detail = orbyn_contracts::PageDetail::Visual {
        differing_pixels: differing,
        total_pixels: total,
        limit_ppm: tolerance.saturating_mul(1000),
        baseline: None,
        truncated: false,
    };
    if within {
        let mut done = ran(CheckOutcome::Pass, description.to_owned(), log, started);
        done.page = Some(detail);
        done.artifacts = artifacts;
        return Ok(done);
    }
    let mut done = ran(CheckOutcome::Fail, description.to_owned(), log, started);
    done.page = Some(detail);
    done.artifacts = artifacts;
    done.names.push(format!("frame: {name}"));
    done.reason = Some(format!(
        "{differing} of {total} pixels differ from the baseline, more than {tolerance} per thousand."
    ));
    Ok(done)
}

/// The count of differing pixels and an image that marks them red over a faded copy of the baseline.
fn diff(baseline: &RgbaImage, actual: &RgbaImage) -> (u64, RgbaImage) {
    let mut marked = RgbaImage::new(baseline.width(), baseline.height());
    let mut differing = 0_u64;
    for (x, y, base) in baseline.enumerate_pixels() {
        let now = actual.get_pixel(x, y);
        let far = base
            .0
            .iter()
            .zip(now.0.iter())
            .any(|(a, b)| a.abs_diff(*b) > CHANNEL);
        if far {
            differing += 1;
            marked.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        } else {
            let [r, g, b, _] = base.0;
            marked.put_pixel(x, y, Rgba([r / 3 + 170, g / 3 + 170, b / 3 + 170, 255]));
        }
    }
    (differing, marked)
}
