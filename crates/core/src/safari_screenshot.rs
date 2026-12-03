//! Full-page stitching for an injected Safari adapter.
//!
//! All dimensions and offsets are **image pixels**, not CSS pixels. The adapter
//! must translate consistently, wait for scrolling/rendering to settle, and
//! supply a document identity that changes on every navigation (including a
//! reload). Images are tightly packed, top-to-bottom RGBA8 viewport pixels.
//! Fixed/sticky elements and content changing without navigation cannot be
//! detected or corrected by this helper.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub document: String,
    pub page_width: u32,
    pub page_height: u32,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub scroll_x: u32,
    pub scroll_y: u32,
}

/// Adapter operations must return only after the browser has settled. Capture
/// must return exactly one viewport in RGBA8, without browser chrome.
pub trait Source {
    fn geometry(&mut self) -> Result<Geometry, String>;
    fn scroll_to(&mut self, x: u32, y: u32) -> Result<(), String>;
    fn capture(&mut self) -> Result<Vec<u8>, String>;
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_width: u32,
    pub max_height: u32,
    /// Maximum combined bytes of the output and one returned viewport tile.
    pub max_bytes: usize,
    pub max_tiles: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    /// Restoration is attempted even after a failed scroll or capture. This
    /// field is set if the original position could not be verified afterwards.
    pub restoration: Option<String>,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(reason) = &self.restoration { write!(f, "; scroll restoration failed: {reason}")?; }
        Ok(())
    }
}
impl std::error::Error for Error {}

fn bytes(w: u32, h: u32) -> Result<usize, String> {
    (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "image dimensions overflow".into())
}

fn same_document(a: &Geometry, b: &Geometry) -> bool {
    a.document == b.document && a.page_width == b.page_width && a.page_height == b.page_height
        && a.viewport_width == b.viewport_width && a.viewport_height == b.viewport_height
}

fn validate(g: &Geometry) -> Result<(), String> {
    if g.document.is_empty() || g.page_width == 0 || g.page_height == 0
        || g.viewport_width == 0 || g.viewport_height == 0
        || g.scroll_x > g.page_width.saturating_sub(g.viewport_width)
        || g.scroll_y > g.page_height.saturating_sub(g.viewport_height) {
        return Err("invalid document geometry or scroll position".into());
    }
    Ok(())
}

/// Stitch the complete document, or return an error without a partial image.
/// The original scroll position is restored and verified on every path after
/// the initial geometry is obtained, including when capture or validation fails.
/// The adapter itself must bound its own capture allocation and encoded input.
pub fn stitch(source: &mut impl Source, limits: Limits) -> Result<Image, Error> {
    let initial = source.geometry().map_err(|message| Error { message, restoration: None })?;
    let result = stitch_inner(source, &initial, limits);
    // Never scroll a replacement document: a navigation can happen while a
    // tile is being captured. A changed layout in the same document may still
    // allow restoration, which is verified below.
    let restoration = source.geometry()
        .and_then(|current| {
            if current.document != initial.document {
                Err("document changed; replacement was not scrolled".into())
            } else {
                source.scroll_to(initial.scroll_x, initial.scroll_y)
            }
        })
        .and_then(|()| source.geometry())
        .and_then(|g| {
            if same_document(&initial, &g) && g.scroll_x == initial.scroll_x && g.scroll_y == initial.scroll_y {
                Ok(())
            } else { Err("document, geometry, or scroll position changed".into()) }
        }).err();
    match (result, restoration) {
        (Ok(image), None) => Ok(image),
        (Err(message), restoration) => Err(Error { message, restoration }),
        (Ok(_), Some(reason)) => Err(Error { message: "screenshot discarded".into(), restoration: Some(reason) }),
    }
}

fn stitch_inner(source: &mut impl Source, initial: &Geometry, limits: Limits) -> Result<Image, String> {
    validate(initial)?;
    let (w, h, vw, vh) = (initial.page_width, initial.page_height, initial.viewport_width, initial.viewport_height);
    if w > limits.max_width || h > limits.max_height { return Err("page dimensions exceed limit".into()); }
    let out_bytes = bytes(w, h)?;
    let tile_bytes = bytes(vw, vh)?;
    if out_bytes.checked_add(tile_bytes).filter(|n| *n <= limits.max_bytes).is_none() {
        return Err("image memory limit exceeded".into());
    }
    let columns = u64::from(w).div_ceil(u64::from(vw));
    let rows = u64::from(h).div_ceil(u64::from(vh));
    if columns.checked_mul(rows).filter(|n| *n <= limits.max_tiles as u64).is_none() {
        return Err("tile count exceeds limit".into());
    }
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(out_bytes).map_err(|_| "cannot allocate screenshot".to_string())?;
    rgba.resize(out_bytes, 0);
    for row in 0..rows {
        for col in 0..columns {
            let left = (col * u64::from(vw)) as u32;
            let top = (row * u64::from(vh)) as u32;
            // The last viewport is clamped by the browser; crop its overlap.
            let x = left.min(w.saturating_sub(vw));
            let y = top.min(h.saturating_sub(vh));
            source.scroll_to(x, y).map_err(|e| format!("scroll failed: {e}"))?;
            let before = source.geometry().map_err(|e| format!("geometry failed: {e}"))?;
            if !same_document(initial, &before) || before.scroll_x != x || before.scroll_y != y {
                return Err("document, geometry, or scroll position changed before capture".into());
            }
            let tile = source.capture().map_err(|e| format!("capture failed: {e}"))?;
            if tile.len() != tile_bytes { return Err("invalid viewport tile size".into()); }
            let after = source.geometry().map_err(|e| format!("geometry failed: {e}"))?;
            if before != after { return Err("document, geometry, or scroll position changed during capture".into()); }
            let copy_width = (w - left).min(vw) as usize;
            let copy_height = (h - top).min(vh) as usize;
            for dy in 0..copy_height {
                let src = (((top - y) as usize + dy) * vw as usize + (left - x) as usize) * 4;
                let dst = (((top as usize + dy) * w as usize) + left as usize) * 4;
                rgba[dst..dst + copy_width * 4].copy_from_slice(&tile[src..src + copy_width * 4]);
            }
        }
    }
    Ok(Image { width: w, height: h, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake { g: Geometry, fail_capture: bool, navigate: bool, fail_restore: bool, original: (u32, u32), scrolls_after_navigation: usize }
    impl Source for Fake {
        fn geometry(&mut self) -> Result<Geometry, String> { Ok(self.g.clone()) }
        fn scroll_to(&mut self, x: u32, y: u32) -> Result<(), String> {
            if self.g.document == "new" { self.scrolls_after_navigation += 1; }
            if self.fail_restore && (x, y) == self.original { return Err("blocked".into()); }
            self.g.scroll_x = x; self.g.scroll_y = y; Ok(())
        }
        fn capture(&mut self) -> Result<Vec<u8>, String> {
            if self.fail_capture { return Err("camera".into()); }
            let mut out = Vec::new();
            for y in 0..self.g.viewport_height { for x in 0..self.g.viewport_width {
                out.extend_from_slice(&[(self.g.scroll_x + x) as u8, (self.g.scroll_y + y) as u8, 7, 255]);
            }}
            if self.navigate { self.g.document = "new".into(); }
            Ok(out)
        }
    }
    fn fake() -> Fake { Fake { g: Geometry { document: "one".into(), page_width: 5, page_height: 5, viewport_width: 3, viewport_height: 3, scroll_x: 1, scroll_y: 1 }, fail_capture: false, navigate: false, fail_restore: false, original: (1, 1), scrolls_after_navigation: 0 } }
    fn limits() -> Limits { Limits { max_width: 100, max_height: 100, max_bytes: 1000, max_tiles: 100 } }
    #[test]
    fn stitches_clamped_overlaps_and_restores() {
        let mut f = fake(); let image = stitch(&mut f, limits()).unwrap();
        for y in 0..5 { for x in 0..5 { let i = (y * 5 + x) * 4; assert_eq!(&image.rgba[i..i+4], &[x as u8, y as u8, 7, 255]); }}
        assert_eq!((f.g.scroll_x, f.g.scroll_y), (1, 1));
    }
    #[test]
    fn stitches_retina_pixels_and_bounded_output() {
        let mut f = fake();
        f.g.page_width *= 2; f.g.page_height *= 2;
        f.g.viewport_width *= 2; f.g.viewport_height *= 2;
        f.g.scroll_x *= 2; f.g.scroll_y *= 2; f.original = (2, 2);
        let image = stitch(&mut f, limits()).unwrap();
        assert_eq!((image.width, image.height), (10, 10));
        for y in 0..10 { for x in 0..10 {
            let i = (y * 10 + x) * 4;
            assert_eq!(&image.rgba[i..i+4], &[x as u8, y as u8, 7, 255]);
        }}
        assert_eq!((f.g.scroll_x, f.g.scroll_y), (2, 2));
        assert!(stitch(&mut f, Limits { max_width: 9, ..limits() }).unwrap_err().message.contains("dimensions"));
        assert!(stitch(&mut f, Limits { max_bytes: 500, ..limits() }).unwrap_err().message.contains("memory"));
    }
    #[test]
    fn restores_after_capture_failure() {
        let mut f = fake(); f.fail_capture = true;
        let e = stitch(&mut f, limits()).unwrap_err(); assert!(e.message.contains("capture failed")); assert_eq!(e.restoration, None);
        assert_eq!((f.g.scroll_x, f.g.scroll_y), (1, 1));
    }
    #[test]
    fn detects_navigation_and_reports_restoration_failure() {
        let mut f = fake(); f.navigate = true;
        let e = stitch(&mut f, limits()).unwrap_err(); assert!(e.message.contains("during capture")); assert!(e.restoration.is_some());
        assert_eq!(f.scrolls_after_navigation, 0);
    }
    #[test]
    fn refuses_limits_and_reports_failed_restoration() {
        let mut f = fake(); f.fail_restore = true;
        let e = stitch(&mut f, Limits { max_bytes: 1, ..limits() }).unwrap_err();
        assert!(e.message.contains("memory limit")); assert!(e.restoration.is_some());
        let mut f = fake(); assert!(stitch(&mut f, Limits { max_tiles: 3, ..limits() }).unwrap_err().message.contains("tile count"));
    }
    #[test]
    fn handles_viewport_larger_than_page() {
        let mut f = fake(); f.g.page_width = 2; f.g.page_height = 2; f.g.scroll_x = 0; f.g.scroll_y = 0; f.original = (0, 0);
        assert_eq!(stitch(&mut f, limits()).unwrap().rgba.len(), 16);
    }
}
