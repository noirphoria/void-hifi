use egui::{Color32, ColorImage, Context, Pos2, Rect, TextureHandle, TextureId, TextureOptions};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const ATLAS_DIM: usize = 2048;
pub const SLOT_DIM: usize = 256;
pub const GRID_SIDE: usize = ATLAS_DIM / SLOT_DIM; // 8
pub const MAX_ATLAS_SLOTS: usize = GRID_SIDE * GRID_SIDE; // 64
const MAX_MISSING_CACHE: usize = 512;

/// Single-texture GPU thumbnail atlas (`2048x2048`, up to 64 crisp covers at `256x256`)
/// so all cover tiles and list rows render in 1 draw call without per-cover GPU texture churn.
pub struct ThumbAtlas {
    tex: Option<TextureHandle>,
    slots: HashMap<PathBuf, (u16, Cell<u64>)>,
    access_clock: Cell<u64>,
    free_slots: Vec<u16>,
    missing: HashSet<PathBuf>,
    next_alloc_slot: u16,
    generation: u64,
}

impl ThumbAtlas {
    pub fn new() -> Self {
        Self {
            tex: None,
            slots: HashMap::new(),
            access_clock: Cell::new(0),
            free_slots: Vec::new(),
            missing: HashSet::new(),
            next_alloc_slot: 0,
            generation: 0,
        }
    }

    #[inline]
    fn next_tick(&self) -> u64 {
        let t = self.access_clock.get().wrapping_add(1);
        self.access_clock.set(t);
        t
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn contains_key(&self, path: &Path) -> bool {
        self.slots.contains_key(path) || self.missing.contains(path)
    }

    pub fn has_image(&self, path: &Path) -> bool {
        self.slots.contains_key(path)
    }

    pub fn get(&self, path: &Path) -> Option<(TextureId, Rect)> {
        let tex = self.tex.as_ref()?;
        let (slot, last_used) = self.slots.get(path)?;
        last_used.set(self.next_tick());
        Some((tex.id(), slot_uv_rect(*slot)))
    }

    #[allow(dead_code)]
    pub fn get_mut_touch(&mut self, path: &Path) -> Option<(TextureId, Rect)> {
        self.get(path)
    }

    pub fn clear(&mut self) {
        self.tex = None;
        self.slots.clear();
        self.access_clock.set(0);
        self.free_slots.clear();
        self.missing.clear();
        self.next_alloc_slot = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn invalidate(&mut self, path: &Path) {
        self.remove_slot(path);
        self.missing.remove(path);
    }

    pub fn insert(
        &mut self,
        ctx: &Context,
        path: PathBuf,
        rgba_opt: Option<(usize, usize, Vec<u8>)>,
    ) {
        let Some((w, h, rgba)) = rgba_opt else {
            self.remove_slot(&path);
            if self.missing.len() >= MAX_MISSING_CACHE {
                self.missing.clear();
            }
            self.missing.insert(path);
            return;
        };

        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            self.missing.insert(path);
            return;
        }

        self.missing.remove(&path);
        let slot_img = fit_rgba_to_slot(w, h, &rgba);

        if self.tex.is_none() {
            let blank = ColorImage::new([ATLAS_DIM, ATLAS_DIM], Color32::TRANSPARENT);
            self.tex = Some(ctx.load_texture("void_thumb_atlas", blank, TextureOptions::LINEAR));
        }

        let slot_id = self.allocate_or_evict_slot(&path);
        let col = (slot_id as usize) % GRID_SIDE;
        let row = (slot_id as usize) / GRID_SIDE;
        if let Some(ref mut tex) = self.tex {
            tex.set_partial([col * SLOT_DIM, row * SLOT_DIM], slot_img, TextureOptions::LINEAR);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn remove_slot(&mut self, path: &Path) {
        if let Some((slot_id, _)) = self.slots.remove(path) {
            self.free_slots.push(slot_id);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn allocate_or_evict_slot(&mut self, path: &Path) -> u16 {
        let tick = self.next_tick();
        if let Some((existing, last_used)) = self.slots.get(path) {
            last_used.set(tick);
            return *existing;
        }
        let slot_id = if let Some(recycled) = self.free_slots.pop() {
            recycled
        } else if (self.next_alloc_slot as usize) < MAX_ATLAS_SLOTS {
            let id = self.next_alloc_slot;
            self.next_alloc_slot += 1;
            id
        } else if let Some(evict_path) = self
            .slots
            .iter()
            .min_by_key(|(_, (_, ts))| ts.get())
            .map(|(p, _)| p.clone())
        {
            self.slots.remove(&evict_path).map(|(id, _)| id).unwrap_or(0)
        } else {
            0
        };
        self.slots.insert(path.to_path_buf(), (slot_id, Cell::new(tick)));
        slot_id
    }
}

#[inline]
pub fn slot_uv_rect(slot_id: u16) -> Rect {
    let col = (slot_id as usize) % GRID_SIDE;
    let row = (slot_id as usize) / GRID_SIDE;
    let inv = 1.0 / (ATLAS_DIM as f32);
    let pad = inv; // 1-texel inset eliminates bleeding across linear-filtered tile edges
    let u0 = (col * SLOT_DIM) as f32 * inv + pad;
    let v0 = (row * SLOT_DIM) as f32 * inv + pad;
    let u1 = ((col + 1) * SLOT_DIM) as f32 * inv - pad;
    let v1 = ((row + 1) * SLOT_DIM) as f32 * inv - pad;
    Rect::from_min_max(Pos2::new(u0, v0), Pos2::new(u1, v1))
}

fn fit_rgba_to_slot(src_w: usize, src_h: usize, rgba: &[u8]) -> ColorImage {
    if src_w == SLOT_DIM && src_h == SLOT_DIM && rgba.len() == SLOT_DIM * SLOT_DIM * 4 {
        return ColorImage::from_rgba_unmultiplied([SLOT_DIM, SLOT_DIM], rgba);
    }
    if let Some(src_img) = image::RgbaImage::from_raw(src_w as u32, src_h as u32, rgba[..(src_w * src_h * 4)].to_vec()) {
        // Center-crop non-square artwork first so covers stay crisp and undistorted
        let square = if src_w != src_h {
            let side = src_w.min(src_h) as u32;
            let x = (src_w as u32 - side) / 2;
            let y = (src_h as u32 - side) / 2;
            image::imageops::crop_imm(&src_img, x, y, side, side).to_image()
        } else {
            src_img
        };
        let resized = if square.width() == SLOT_DIM as u32 && square.height() == SLOT_DIM as u32 {
            square
        } else {
            image::imageops::resize(
                &square,
                SLOT_DIM as u32,
                SLOT_DIM as u32,
                image::imageops::FilterType::Lanczos3,
            )
        };
        return ColorImage::from_rgba_unmultiplied([SLOT_DIM, SLOT_DIM], resized.as_raw());
    }
    ColorImage::new([SLOT_DIM, SLOT_DIM], Color32::TRANSPARENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_uv_has_clean_inset_and_no_overlap() {
        let uv0 = slot_uv_rect(0);
        let uv1 = slot_uv_rect(1);
        let uv_next_row = slot_uv_rect(GRID_SIDE as u16);
        assert!(uv0.left() > 0.0);
        assert!(uv0.right() < uv1.left());
        assert!(uv0.bottom() < uv_next_row.top());
        assert!(uv1.width() > 0.1 && uv1.width() < 0.13);
    }

    #[test]
    fn thumb_atlas_alloc_evict_and_clear() {
        let ctx = egui::Context::default();
        let mut atlas = ThumbAtlas::new();
        let px = vec![200_u8; SLOT_DIM * SLOT_DIM * 4];
        for i in 0..MAX_ATLAS_SLOTS {
            atlas.insert(
                &ctx,
                PathBuf::from(format!("track_{i}.flac")),
                Some((SLOT_DIM, SLOT_DIM, px.clone())),
            );
        }
        assert!(atlas.get_mut_touch(Path::new("track_0.flac")).is_some());
        atlas.insert(
            &ctx,
            PathBuf::from("track_evict.flac"),
            Some((SLOT_DIM, SLOT_DIM, px)),
        );
        assert!(atlas.has_image(Path::new("track_0.flac")));
        assert!(!atlas.has_image(Path::new("track_1.flac")));
        assert!(atlas.has_image(Path::new("track_evict.flac")));

        atlas.insert(&ctx, PathBuf::from("missing.flac"), None);
        assert!(atlas.contains_key(Path::new("missing.flac")));
        assert!(!atlas.has_image(Path::new("missing.flac")));

        atlas.clear();
        assert!(!atlas.contains_key(Path::new("track_evict.flac")));
        assert!(!atlas.contains_key(Path::new("missing.flac")));
    }
}
