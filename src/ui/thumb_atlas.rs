use egui::{Color32, ColorImage, Context, Pos2, Rect, TextureHandle, TextureId, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

pub const ATLAS_DIM: usize = 1024;
pub const SLOT_DIM: usize = 128;
pub const GRID_SIDE: usize = ATLAS_DIM / SLOT_DIM; // 8
pub const MAX_ATLAS_SLOTS: usize = GRID_SIDE * GRID_SIDE; // 64
const MAX_MISSING_CACHE: usize = 512;

/// Single-texture GPU thumbnail atlas (`1024x1024`, up to 64 covers at `128x128`)
/// so all cover tiles and list rows render in 1 draw call without per-cover GPU texture churn.
pub struct ThumbAtlas {
    tex: Option<TextureHandle>,
    slots: HashMap<PathBuf, u16>,
    lru: VecDeque<PathBuf>,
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
            lru: VecDeque::new(),
            free_slots: Vec::new(),
            missing: HashSet::new(),
            next_alloc_slot: 0,
            generation: 0,
        }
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
        let &slot = self.slots.get(path)?;
        Some((tex.id(), slot_uv_rect(slot)))
    }

    #[allow(dead_code)]
    pub fn get_mut_touch(&mut self, path: &Path) -> Option<(TextureId, Rect)> {
        let slot = *self.slots.get(path)?;
        if self.lru.back().is_none_or(|p| p.as_path() != path) {
            if let Some(pos) = self.lru.iter().position(|p| p.as_path() == path) {
                if let Some(p) = self.lru.remove(pos) {
                    self.lru.push_back(p);
                }
            }
        }
        let tex = self.tex.as_ref()?;
        Some((tex.id(), slot_uv_rect(slot)))
    }

    pub fn clear(&mut self) {
        self.tex = None;
        self.slots.clear();
        self.lru.clear();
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
        if let Some(slot_id) = self.slots.remove(path) {
            self.lru.retain(|p| p.as_path() != path);
            self.free_slots.push(slot_id);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn allocate_or_evict_slot(&mut self, path: &Path) -> u16 {
        if let Some(&existing) = self.slots.get(path) {
            self.lru.retain(|p| p.as_path() != path);
            self.lru.push_back(path.to_path_buf());
            return existing;
        }
        let slot_id = if let Some(recycled) = self.free_slots.pop() {
            recycled
        } else if (self.next_alloc_slot as usize) < MAX_ATLAS_SLOTS {
            let id = self.next_alloc_slot;
            self.next_alloc_slot += 1;
            id
        } else if let Some(evict_path) = self.lru.pop_front() {
            self.slots.remove(&evict_path).unwrap_or(0)
        } else {
            0
        };
        self.slots.insert(path.to_path_buf(), slot_id);
        self.lru.push_back(path.to_path_buf());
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
    let mut dst = vec![0_u8; SLOT_DIM * SLOT_DIM * 4];
    let sx_scale = src_w as f32 / SLOT_DIM as f32;
    let sy_scale = src_h as f32 / SLOT_DIM as f32;
    for y in 0..SLOT_DIM {
        let fy = ((y as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (src_h - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = fy - y0 as f32;
        for x in 0..SLOT_DIM {
            let fx = ((x as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (src_w - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = fx - x0 as f32;

            let i00 = (y0 * src_w + x0) * 4;
            let i10 = (y0 * src_w + x1) * 4;
            let i01 = (y1 * src_w + x0) * 4;
            let i11 = (y1 * src_w + x1) * 4;
            let out_i = (y * SLOT_DIM + x) * 4;
            for c in 0..4 {
                let top = rgba[i00 + c] as f32 * (1.0 - wx) + rgba[i10 + c] as f32 * wx;
                let bot = rgba[i01 + c] as f32 * (1.0 - wx) + rgba[i11 + c] as f32 * wx;
                dst[out_i + c] = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    ColorImage::from_rgba_unmultiplied([SLOT_DIM, SLOT_DIM], &dst)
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
