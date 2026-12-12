//! Image previews for binary files in a Git diff (Review and the Git page).
//!
//! Git reports a changed picture as "Binary files differ"; this module turns
//! that row into something a reader can judge: the old and new pictures side
//! by side, each with its pixel size and file size.
//!
//! The diff's two revisions are known when it is collected
//! ([`crate::git::ReviewDiff::range`]), so each side of an image is the blob
//! `<rev>:<path>`. [`jobs`] lists the images a snapshot shows (per section
//! when the Git page groups Staged and Changes, which diff different
//! revisions); [`load`] reads them **off the UI thread**, keyed by blob id in
//! a cache, so the watcher's refreshes re-read nothing that did not change.
//! A side that does not exist at its revision (an added or deleted image) is
//! `None`; a blob over [`MAX_BLOB_BYTES`] keeps its size and skips the
//! picture.
//!
//! The picture is decoded here too, off the UI thread, into a bounded still
//! thumbnail ([`RenderImage`]): one frame (an animated GIF shows its first),
//! at most [`MAX_DECODE_PIXELS`] decoded and [`THUMB_W`] × [`THUMB_H`] kept.
//! Handing GPUI the raw bytes instead would decode every GIF frame at full
//! size and keep the result in its asset cache for the whole run. The pane
//! that shows these releases each texture once its side leaves the cache.
//!
//! The snapshot itself stays free of revisions: an uncommitted capture gets a
//! new commit id on every refresh, and the diff's equality check must not see
//! that as a change.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{ImageFormat, RenderImage};

use crate::review::{FileStatus, LineKind, Snapshot};

/// A blob larger than this shows its size but no picture.
pub(crate) const MAX_BLOB_BYTES: u64 = 20 * 1024 * 1024;

/// At most this many images load per diff; the rest keep the binary row.
pub(crate) const MAX_IMAGES: usize = 32;

/// A picture whose header declares more pixels than this is not decoded
/// (6000 × 6000; the transient RGBA buffer stays under ~150 MB).
pub(crate) const MAX_DECODE_PIXELS: u64 = 36_000_000;

/// The kept thumbnail's bounds: twice the diff row's widest box (320 × 160
/// points), so it stays sharp on a Retina display.
pub(crate) const THUMB_W: u32 = 640;
pub(crate) const THUMB_H: u32 = 320;

/// The picture's format from its extension; `None` for anything we do not
/// preview (SVG is text and diffs as text, so it never reaches here).
pub(crate) fn image_format(path: &str) -> Option<ImageFormat> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        _ => return None,
    })
}

/// One image to load: its file row and the blob spec of each side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImageJob {
    pub file_index: usize,
    pub path: String,
    /// `<rev>:<path>` before and after the change.
    pub old: String,
    pub new: String,
}

/// The binary image files in `snapshot`, with the revisions they were
/// diffed between. `range` answers for a section label (`None` outside a
/// grouped diff); a section with no range (the conversation's own
/// changes) loads nothing.
pub(crate) fn jobs(
    snapshot: &Snapshot,
    range: impl Fn(Option<&str>) -> Option<(String, String)>,
) -> Vec<ImageJob> {
    let mut out = Vec::new();
    let mut section: Option<&str> = None;
    for line in &snapshot.lines {
        match &line.kind {
            LineKind::SectionHeader { label, .. } => section = Some(label.as_str()),
            LineKind::FileHeader => {
                let Some(file) = snapshot.files.get(line.file_index) else {
                    continue;
                };
                if file.status != FileStatus::Binary || image_format(&file.path).is_none() {
                    continue;
                }
                let Some((from, to)) = range(section) else {
                    continue;
                };
                out.push(ImageJob {
                    file_index: line.file_index,
                    path: file.path.clone(),
                    old: format!("{from}:{}", file.path),
                    new: format!("{to}:{}", file.path),
                });
                if out.len() == MAX_IMAGES {
                    break;
                }
            }
            _ => {}
        }
    }
    out
}

/// What a side shows in its box.
#[derive(Debug)]
pub(crate) enum Picture {
    /// The decoded thumbnail.
    Shown(Arc<RenderImage>),
    /// Over [`MAX_BLOB_BYTES`] or [`MAX_DECODE_PIXELS`]: size only.
    TooLarge,
    /// The bytes did not decode: an empty box.
    Unreadable,
}

/// One side of a changed image.
#[derive(Debug)]
pub(crate) struct ImageSide {
    pub picture: Picture,
    pub bytes: u64,
    /// Pixel size, when the header could be read.
    pub dims: Option<(u32, u32)>,
}

impl ImageSide {
    /// The thumbnail, when there is one.
    pub(crate) fn render_image(&self) -> Option<&Arc<RenderImage>> {
        match &self.picture {
            Picture::Shown(image) => Some(image),
            Picture::TooLarge | Picture::Unreadable => None,
        }
    }

    /// "1280 × 800 · 245.3 KB", or the size alone when the header is unread.
    pub(crate) fn caption(&self) -> String {
        let size = crate::skills::format_size(self.bytes);
        match self.dims {
            Some((w, h)) => format!("{w} × {h} · {size}"),
            None => size,
        }
    }
}

/// Both sides of one image; a missing side was added or deleted.
#[derive(Debug, Clone, Default)]
pub(crate) struct ImagePreview {
    pub old: Option<Arc<ImageSide>>,
    pub new: Option<Arc<ImageSide>>,
}

/// Whether two loads show the same pictures (the same decoded sides on the
/// same rows), so a refresh that changed nothing does not relayout.
pub(crate) fn same_previews(
    a: &HashMap<usize, ImagePreview>,
    b: &HashMap<usize, ImagePreview>,
) -> bool {
    let same = |x: &Option<Arc<ImageSide>>, y: &Option<Arc<ImageSide>>| match (x, y) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    a.len() == b.len()
        && a.iter().all(|(row, p)| {
            b.get(row)
                .is_some_and(|q| same(&p.old, &q.old) && same(&p.new, &q.new))
        })
}

/// Decoded sides by blob id, shared across loads of the same pane.
pub(crate) type BlobCache = HashMap<String, Arc<ImageSide>>;

/// Read every job's sides through `git` in `cwd`: blob ids first (cheap),
/// then only the blobs the cache does not hold. Blocking: call it from a
/// background task. Returns the previews by file row and the new cache
/// (only the blobs still in use, so it never grows without bound).
pub(crate) fn load(
    cwd: &Path,
    jobs: &[ImageJob],
    cache: &BlobCache,
) -> (HashMap<usize, ImagePreview>, BlobCache) {
    let mut previews = HashMap::new();
    let mut kept = BlobCache::new();
    for job in jobs {
        if image_format(&job.path).is_none() {
            continue;
        }
        let mut side = |spec: &str| -> Option<Arc<ImageSide>> {
            let oid = blob_id(cwd, spec)?;
            let side = match cache.get(&oid).or_else(|| kept.get(&oid)) {
                Some(side) => side.clone(),
                None => Arc::new(read_side(cwd, &oid)?),
            };
            kept.insert(oid, side.clone());
            Some(side)
        };
        let old = side(&job.old);
        let new = side(&job.new);
        if old.is_some() || new.is_some() {
            previews.insert(job.file_index, ImagePreview { old, new });
        }
    }
    (previews, kept)
}

/// The blob id at `spec`, or `None` when the path does not exist there.
fn blob_id(cwd: &Path, spec: &str) -> Option<String> {
    let out = crate::git::run_git(cwd, &["rev-parse", "--verify", "--quiet", spec]).ok()?;
    (!out.is_empty()).then_some(out)
}

fn read_side(cwd: &Path, oid: &str) -> Option<ImageSide> {
    let bytes: u64 = crate::git::run_git(cwd, &["cat-file", "-s", oid])
        .ok()?
        .parse()
        .ok()?;
    if bytes > MAX_BLOB_BYTES {
        return Some(ImageSide {
            picture: Picture::TooLarge,
            bytes,
            dims: None,
        });
    }
    let output = crate::git::command(cwd)
        .args(["cat-file", "blob", oid])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(side_from_bytes(&output.stdout))
}

/// A side from its bytes: the pixel size from the header, then — when that
/// size is within [`MAX_DECODE_PIXELS`] — one decoded frame shrunk to the
/// thumbnail. Blocking: call it from a background task.
pub(crate) fn side_from_bytes(bytes: &[u8]) -> ImageSide {
    let reader = || {
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()
    };
    let dims = reader().and_then(|reader| reader.into_dimensions().ok());
    let picture = match dims {
        Some((w, h)) if u64::from(w) * u64::from(h) > MAX_DECODE_PIXELS => Picture::TooLarge,
        Some(_) => reader()
            .and_then(|reader| reader.decode().ok())
            .map_or(Picture::Unreadable, |decoded| Picture::Shown(thumbnail(decoded))),
        None => Picture::Unreadable,
    };
    ImageSide {
        bytes: bytes.len() as u64,
        dims,
        picture,
    }
}

/// `decoded` within [`THUMB_W`] × [`THUMB_H`] (never enlarged), as the
/// BGRA frame GPUI paints.
fn thumbnail(decoded: image::DynamicImage) -> Arc<RenderImage> {
    let decoded = if decoded.width() > THUMB_W || decoded.height() > THUMB_H {
        decoded.thumbnail(THUMB_W, THUMB_H)
    } else {
        decoded
    };
    let mut pixels = decoded.into_rgba8();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// The thumbnails in `old` that `new` no longer holds: textures the pane
/// can release. Matched by identity, so a side kept across loads stays.
pub(crate) fn retired_images(old: &BlobCache, new: &BlobCache) -> Vec<Arc<RenderImage>> {
    old.iter()
        .filter(|(oid, side)| {
            new.get(*oid)
                .is_none_or(|kept| !Arc::ptr_eq(kept, side))
        })
        .filter_map(|(_, side)| side.render_image().cloned())
        .collect()
}

/// The working directory a pane diffs in, for the loader.
pub(crate) fn cwd_or_current(workspace: Option<&PathBuf>) -> PathBuf {
    workspace
        .cloned()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{self, Source};
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::new(w, h)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("encode");
        out
    }

    #[test]
    fn only_binary_images_with_a_range_become_jobs() {
        let numstat = "-\t-\tshot.png\n-\t-\tblob.bin\n1\t0\ta.txt\n";
        let patch = "diff --git a/shot.png b/shot.png\nBinary files a/shot.png and b/shot.png differ\n\
diff --git a/blob.bin b/blob.bin\nBinary files a/blob.bin and b/blob.bin differ\n\
diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1 @@\n+x\n";
        let snapshot = review::parse_collected(Source::Uncommitted, numstat, patch, true);
        let found = jobs(&snapshot, |_| Some(("HEAD".into(), "abc".into())));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, "shot.png");
        assert_eq!(found[0].old, "HEAD:shot.png");
        assert_eq!(found[0].new, "abc:shot.png");
        assert!(jobs(&snapshot, |_| None).is_empty(), "no range, no job");
    }

    #[test]
    fn a_caption_names_pixels_and_bytes() {
        let side = side_from_bytes(&png(3, 2));
        assert_eq!(side.dims, Some((3, 2)));
        assert!(side.caption().starts_with("3 × 2 · "), "{}", side.caption());
        assert!(side.caption().ends_with(" B"));
        assert!(image_format("A/B.JPEG").is_some());
        assert!(image_format("logo.svg").is_none(), "SVG diffs as text");
    }

    /// The bytes of a PNG whose header claims `w` × `h` with an empty data
    /// chunk: enough for the size check, nothing to decode.
    fn png_header_only(w: u32, h: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in bytes {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
                }
            }
            !crc
        }
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend(w.to_be_bytes());
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([8, 6, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend(13u32.to_be_bytes());
        out.extend(&ihdr);
        out.extend(crc32(&ihdr).to_be_bytes());
        // An empty IDAT: the header reader stops at the first data chunk.
        out.extend(0u32.to_be_bytes());
        out.extend(b"IDAT");
        out.extend(crc32(b"IDAT").to_be_bytes());
        out
    }

    #[test]
    fn a_large_picture_keeps_only_a_bounded_thumbnail() {
        let side = side_from_bytes(&png(2000, 100));
        assert_eq!(side.dims, Some((2000, 100)), "the caption keeps the real size");
        let image = side.render_image().expect("decoded");
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (640, 32));
        assert_eq!(image.frame_count(), 1);
    }

    #[test]
    fn an_animated_gif_decodes_one_frame() {
        let mut out = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
            let frames = (0..5).map(|_| image::Frame::new(image::RgbaImage::new(1000, 50)));
            encoder.encode_frames(frames).expect("encode gif");
        }
        let side = side_from_bytes(&out);
        let image = side.render_image().expect("decoded");
        assert_eq!(image.frame_count(), 1, "the first frame stands for it");
        assert_eq!(image.size(0).width.0, 640);
    }

    #[test]
    fn too_many_pixels_or_bad_bytes_skip_the_decode() {
        let huge = side_from_bytes(&png_header_only(10_000, 10_000));
        assert_eq!(huge.dims, Some((10_000, 10_000)));
        assert!(matches!(huge.picture, Picture::TooLarge), "{:?}", huge.picture);
        let junk = side_from_bytes(b"not an image");
        assert!(matches!(junk.picture, Picture::Unreadable), "{:?}", junk.picture);
    }

    #[test]
    fn retired_images_are_the_sides_a_load_dropped() {
        let kept = Arc::new(side_from_bytes(&png(2, 2)));
        let gone = Arc::new(side_from_bytes(&png(3, 3)));
        let old: BlobCache = [("a".into(), kept.clone()), ("b".into(), gone.clone())].into();
        let new: BlobCache = [("a".into(), kept)].into();
        let retired = retired_images(&old, &new);
        assert_eq!(retired.len(), 1);
        assert!(Arc::ptr_eq(&retired[0], gone.render_image().unwrap()));
        assert!(retired_images(&new, &new).is_empty());
    }

    #[test]
    fn loads_both_sides_from_git_and_reuses_the_cache() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        git(root, &["init", "-q"]);
        std::fs::write(root.join("pic.png"), png(4, 4)).unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "one"]);
        std::fs::write(root.join("pic.png"), png(8, 2)).unwrap();
        std::fs::write(root.join("new.png"), png(1, 1)).unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "two"]);

        let job = |ix, path: &str| ImageJob {
            file_index: ix,
            path: path.into(),
            old: format!("HEAD~1:{path}"),
            new: format!("HEAD:{path}"),
        };
        let jobs = [job(0, "pic.png"), job(1, "new.png")];
        let (previews, cache) = load(root, &jobs, &BlobCache::new());
        let pic = &previews[&0];
        assert_eq!(pic.old.as_ref().unwrap().dims, Some((4, 4)));
        assert_eq!(pic.new.as_ref().unwrap().dims, Some((8, 2)));
        let added = &previews[&1];
        assert!(added.old.is_none(), "added: no old side");
        assert_eq!(added.new.as_ref().unwrap().dims, Some((1, 1)));
        assert_eq!(cache.len(), 3);

        let (again, _) = load(root, &jobs, &cache);
        assert!(
            Arc::ptr_eq(again[&0].new.as_ref().unwrap(), pic.new.as_ref().unwrap()),
            "an unchanged blob is not read again"
        );
    }
}
