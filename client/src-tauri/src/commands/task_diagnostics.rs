//! Task-scoped diagnostic evidence construction.
//!
//! Attach supported, redacted screenshots newly written to `on_error/` after a task starts.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use zip::write::SimpleFileOptions;
use zip::ZipWriter;

const MAX_IMAGE_RAW_BYTES: u64 = 5 * 1024 * 1024;
/// The Rust Sentry SDK stores an attachment in a `Vec<u8>`, so also bound the final
/// ZIP allocation. ZIP metadata can push a raw selection just below the cap over it.
const MAX_IMAGE_BUNDLE_BYTES: usize = 5 * 1024 * 1024;
const MAX_IMAGE_FILES: usize = 128;
/// Bound directory walking independently from file sizes. Limit hits are carried
/// into the Sentry event as diagnostic warnings.
const MAX_DISCOVERY_ENTRIES: usize = 8 * 1024;
const MAX_DISCOVERY_DEPTH: usize = 16;
/// Filesystems may expose a slightly older mtime than the task-start wall clock.
const MTIME_TOLERANCE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct TaskEvidenceStart {
    root: PathBuf,
    started_at: SystemTime,
    existing_images: BTreeMap<PathBuf, FileStamp>,
    warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RouteTelemetryStart {
    dir: PathBuf,
    started_at: SystemTime,
    lengths: BTreeMap<PathBuf, u64>,
}

#[derive(Debug)]
pub struct TaskEvidenceSelection {
    images: Vec<ImageEntry>,
    warnings: Vec<String>,
    image_root: PathBuf,
    image_started_at: SystemTime,
    existing_images: BTreeMap<PathBuf, FileStamp>,
}

/// A candidate screenshot refresh captured during the bounded post-failure settle
/// window. The caller must verify that the task evidence epoch is still current
/// before applying it.
#[derive(Debug)]
pub struct TaskImageRefresh {
    images: Vec<ImageEntry>,
    warnings: Vec<String>,
}

#[derive(Debug)]
struct ImageEntry {
    source: File,
    archive_name: String,
    len: u64,
    stamp: FileStamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug)]
pub struct ImageBundle {
    pub buffer: Vec<u8>,
    pub filename: String,
    pub image_count: usize,
    pub selected_raw_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub enum ImageBundleError {
    NoEvidence,
    TooLarge {
        selected_raw_bytes: u64,
        bundle_bytes: Option<usize>,
    },
    Io(String),
}

impl std::fmt::Display for ImageBundleError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoEvidence => formatter.write_str("no task-scoped evidence was found"),
            Self::TooLarge {
                selected_raw_bytes,
                bundle_bytes,
            } => write!(
                formatter,
                "task screenshot evidence is too large (raw={selected_raw_bytes}, bundle={})",
                bundle_bytes
                    .map(|size| size.to_string())
                    .unwrap_or_else(|| "not-built".to_string())
            ),
            Self::Io(message) => formatter.write_str(message),
        }
    }
}

/// Snapshot task-relevant file boundaries. Discovery failures are intentionally
/// best-effort: the eventual Sentry error event must still be sent without a bundle.
pub fn capture_task_start(root: &Path) -> TaskEvidenceStart {
    // Record the wall-clock boundary before discovery. A fast failure may write an
    // on_error image while the directory is being walked; it must not be treated as
    // predating the task merely because discovery took time.
    let started_at = SystemTime::now();
    let mut existing_images = BTreeMap::new();
    let (files, warnings) = discover_files(root);

    for path in files {
        let Some(relative) = safe_relative_path(root, &path) else {
            continue;
        };
        if is_on_error_image(relative) {
            if let Ok(metadata) = path.metadata() {
                let stamp = file_stamp(&metadata);
                // A screenshot created while discovery is running belongs to this
                // task, not the pre-task baseline. Unknown mtimes stay in the
                // baseline because ownership cannot be proven safely.
                if stamp.modified.is_none_or(|modified| modified < started_at) {
                    existing_images.insert(relative.to_path_buf(), stamp);
                }
            }
        }
    }

    TaskEvidenceStart {
        root: root.to_path_buf(),
        started_at,
        existing_images,
        warnings,
    }
}

/// Snapshot `.jsonl` file offsets inside `debug/route_telemetry/` at task start.
pub fn capture_route_telemetry_start(root: &Path) -> RouteTelemetryStart {
    let started_at = SystemTime::now();
    let dir = root.join("route_telemetry");
    let mut lengths = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
            {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        lengths.insert(path, meta.len());
                    }
                }
            }
        }
    }
    RouteTelemetryStart {
        dir,
        started_at,
        lengths,
    }
}

/// Read newly appended route telemetry JSONL records since the task started.
pub fn read_route_telemetry_records(start: &RouteTelemetryStart) -> Vec<serde_json::Value> {
    const MAX_ROUTE_TELEMETRY_BYTES: u64 = 512 * 1024;
    const MAX_ROUTE_RECORDS: usize = 32;

    let Ok(entries) = std::fs::read_dir(&start.dir) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    let mut total_bytes = 0u64;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if records.len() >= MAX_ROUTE_RECORDS || total_bytes >= MAX_ROUTE_TELEMETRY_BYTES {
            break;
        }
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
        {
            continue;
        }
        let Ok(mut file) = File::open(&path) else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let end = metadata.len();
        let offset = match start.lengths.get(&path).copied() {
            Some(prev) if end > prev => prev,
            Some(_) => continue,
            None if modified_since(&metadata, start.started_at) && end > 0 => 0,
            None => continue,
        };
        let read_len = (end - offset).min(MAX_ROUTE_TELEMETRY_BYTES - total_bytes);
        if read_len == 0 || file.seek(SeekFrom::Start(offset)).is_err() {
            continue;
        }
        let mut buf = Vec::with_capacity(read_len as usize);
        if (&mut file).take(read_len).read_to_end(&mut buf).is_err() {
            continue;
        }
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        let text = String::from_utf8_lossy(&buf);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if value.is_object() {
                    records.push(value);
                    if records.len() >= MAX_ROUTE_RECORDS {
                        break;
                    }
                }
            }
        }
    }
    records
}

/// Freeze already-visible screenshots as soon as the outer
/// SavedTask reaches its terminal callback. A bounded, epoch-checked screenshot
/// refresh may replace or extend the image selection afterward.
pub fn capture_task_end(start: TaskEvidenceStart) -> TaskEvidenceSelection {
    let (images, mut warnings) =
        select_images(&start.root, start.started_at, &start.existing_images);
    warnings.extend(start.warnings);
    warnings.sort();
    warnings.dedup();
    TaskEvidenceSelection {
        images,
        warnings,
        image_root: start.root,
        image_started_at: start.started_at,
        existing_images: start.existing_images,
    }
}

/// Capture screenshots visible during the bounded post-failure settle window.
///
/// This function only opens stable file generations and returns them as an opaque
/// candidate. The caller owns the task epoch check and must discard stale candidates.
pub fn capture_task_image_refresh(selection: &TaskEvidenceSelection) -> TaskImageRefresh {
    let (images, warnings) = select_images(
        &selection.image_root,
        selection.image_started_at,
        &selection.existing_images,
    );
    TaskImageRefresh { images, warnings }
}

/// Merge a refresh only after its task epoch has been revalidated. Existing stable
/// handles are retained when the observed generation did not change; growing or
/// replaced files are upgraded to the newest safely opened generation.
pub fn apply_task_image_refresh(selection: &mut TaskEvidenceSelection, refresh: TaskImageRefresh) {
    for image in refresh.images {
        if let Some(index) = selection
            .images
            .iter()
            .position(|existing| existing.archive_name == image.archive_name)
        {
            if selection.images[index].stamp != image.stamp {
                selection.images[index] = image;
            }
        } else {
            selection.images.push(image);
        }
    }
    selection
        .images
        .sort_by(|left, right| left.archive_name.cmp(&right.archive_name));
    selection.warnings.extend(refresh.warnings);
    selection.warnings.sort();
    selection.warnings.dedup();
}

/// Build a screenshots-only ZIP attachment from an already-frozen task selection.
pub fn build_image_bundle(
    mut selection: TaskEvidenceSelection,
    run_id: &str,
    maa_task_id: i64,
) -> Result<ImageBundle, ImageBundleError> {
    if selection.images.is_empty() {
        return Err(ImageBundleError::NoEvidence);
    }
    let selected_raw_bytes = selection
        .images
        .iter()
        .map(|entry| entry.len)
        .fold(0u64, u64::saturating_add);
    if selected_raw_bytes > MAX_IMAGE_RAW_BYTES {
        return Err(ImageBundleError::TooLarge {
            selected_raw_bytes,
            bundle_bytes: None,
        });
    }

    let cursor = Cursor::new(Vec::new());
    let mut archive = ZipWriter::new(cursor);
    // PNG payloads are already compressed. Deflating them again costs CPU and
    // commonly makes screenshots slightly larger, while Sentry bills final bytes.
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let mut image_count = 0;
    for entry in &mut selection.images {
        let mut bytes = Vec::new();
        let mut selected = (&mut entry.source).take(entry.len);
        if let Err(error) = selected.read_to_end(&mut bytes) {
            log::debug!("could not read diagnostic screenshot: {error}");
            continue;
        }
        let sanitized = match super::diagnostic_images::sanitize_png(&bytes) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::debug!("skipped diagnostic screenshot: {error}");
                continue;
            }
        };
        image_count += 1;
        archive
            .start_file(format!("screenshot-{image_count}.png"), options)
            .map_err(|error| ImageBundleError::Io(format!("start ZIP entry: {error}")))?;
        archive
            .write_all(&sanitized)
            .map_err(|error| ImageBundleError::Io(format!("write ZIP entry: {error}")))?;
    }
    if image_count == 0 {
        return Err(ImageBundleError::NoEvidence);
    }

    let buffer = archive
        .finish()
        .map_err(|error| ImageBundleError::Io(format!("finish screenshot ZIP: {error}")))?
        .into_inner();
    if buffer.len() > MAX_IMAGE_BUNDLE_BYTES {
        return Err(ImageBundleError::TooLarge {
            selected_raw_bytes,
            bundle_bytes: Some(buffer.len()),
        });
    }

    Ok(ImageBundle {
        buffer,
        filename: format!("mxu-task-failure-{run_id}-{maa_task_id}-screenshots.zip"),
        image_count,
        selected_raw_bytes,
        warnings: selection.warnings,
    })
}

fn select_images(
    root: &Path,
    started_at: SystemTime,
    existing_images: &BTreeMap<PathBuf, FileStamp>,
) -> (Vec<ImageEntry>, Vec<String>) {
    let (files, mut warnings) = discover_files(root);
    let mut images = Vec::new();
    for path in files {
        let Some(relative) = safe_relative_path(root, &path) else {
            continue;
        };
        if !is_on_error_image(relative) {
            continue;
        }
        let Some(archive_name) = normalize_archive_path(relative) else {
            continue;
        };
        let source = match File::open(&path) {
            Ok(source) => source,
            Err(error) => {
                log::debug!("could not open diagnostic screenshot: {error}");
                push_warning(&mut warnings, "open_image_failed");
                continue;
            }
        };
        let metadata = match source.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                log::debug!("could not inspect diagnostic screenshot: {error}");
                push_warning(&mut warnings, "read_image_metadata_failed");
                continue;
            }
        };
        if !should_include_image(relative, &metadata, started_at, existing_images) {
            continue;
        }
        if images.len() >= MAX_IMAGE_FILES {
            push_warning(
                &mut warnings,
                &format!("image_file_limit_reached:{MAX_IMAGE_FILES}"),
            );
            break;
        }
        let stamp = file_stamp(&metadata);
        images.push(ImageEntry {
            source,
            archive_name,
            len: stamp.len,
            stamp,
        });
    }
    images.sort_by(|left, right| left.archive_name.cmp(&right.archive_name));
    warnings.sort();
    warnings.dedup();
    (images, warnings)
}

fn should_include_image(
    relative: &Path,
    metadata: &std::fs::Metadata,
    started_at: SystemTime,
    existing_images: &BTreeMap<PathBuf, FileStamp>,
) -> bool {
    if !modified_since(metadata, started_at) {
        return false;
    }
    existing_images
        .get(relative)
        .is_none_or(|previous| *previous != file_stamp(metadata))
}

fn file_stamp(metadata: &std::fs::Metadata) -> FileStamp {
    FileStamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    }
}

fn discover_files(root: &Path) -> (Vec<PathBuf>, Vec<String>) {
    if !root.is_dir() {
        return (Vec::new(), Vec::new());
    }

    let mut files = Vec::new();
    let mut warnings = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    let mut visited_entries = 0usize;
    'walk: while let Some((directory, depth)) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => {
                push_warning(&mut warnings, "discovery_read_directory_failed");
                continue;
            }
        };
        for entry in entries {
            if visited_entries >= MAX_DISCOVERY_ENTRIES {
                push_warning(
                    &mut warnings,
                    &format!("discovery_entry_limit_reached:{MAX_DISCOVERY_ENTRIES}"),
                );
                break 'walk;
            }
            visited_entries += 1;

            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    push_warning(&mut warnings, "discovery_read_entry_failed");
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => {
                    push_warning(&mut warnings, "discovery_file_type_failed");
                    continue;
                }
            };
            if file_type.is_symlink() {
                push_warning(&mut warnings, "discovery_symlink_skipped");
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                let relative = path.strip_prefix(root).unwrap_or(&path);
                if first_component_is(relative, "vision")
                    || first_component_is(relative, "route_telemetry")
                {
                    continue;
                }
                if depth >= MAX_DISCOVERY_DEPTH {
                    push_warning(
                        &mut warnings,
                        &format!("discovery_depth_limit_reached:{MAX_DISCOVERY_DEPTH}"),
                    );
                    continue;
                }
                pending.push((path, depth + 1));
            } else if file_type.is_file() {
                files.push(path);
            }
        }
    }
    (files, warnings)
}

fn push_warning(warnings: &mut Vec<String>, warning: &str) {
    if !warnings.iter().any(|existing| existing == warning) {
        warnings.push(warning.to_string());
    }
}

fn safe_relative_path<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    let relative = path.strip_prefix(root).ok()?;
    if relative
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        Some(relative)
    } else {
        None
    }
}

fn normalize_archive_path(path: &Path) -> Option<String> {
    let components: Option<Vec<String>> = path
        .components()
        .map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let value = components?.join("/");
    (!value.is_empty()).then_some(value)
}

fn first_component_is(path: &Path, expected: &str) -> bool {
    path.components()
        .next()
        .and_then(|component| match component {
            Component::Normal(value) => value.to_str(),
            _ => None,
        })
        .is_some_and(|value| value.eq_ignore_ascii_case(expected))
}

fn is_on_error_image(relative: &Path) -> bool {
    if !first_component_is(relative, "on_error") {
        return false;
    }
    relative
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|extension| extension == "png")
}

fn modified_since(metadata: &std::fs::Metadata, started_at: SystemTime) -> bool {
    metadata.modified().is_ok_and(|modified| {
        modified
            .checked_add(MTIME_TOLERANCE)
            .is_some_and(|adjusted| adjusted >= started_at)
    })
}
