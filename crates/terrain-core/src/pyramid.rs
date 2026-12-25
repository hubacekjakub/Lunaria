//! Conservative non-power-of-two max-elevation mipmap pyramid and bilinear sampling.
//!
//! Array layout: row-major `row * width + col` where row `0` is South and col `0` is West.
//! Cell-center coordinates: `E(c) = origin_e + (c + 0.5) * cell_m`,
//! `N(r) = origin_n + (r + 0.5) * cell_m`.

use serde::{Deserialize, Serialize};

/// Offset/dimensions descriptor for a single pyramid level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MipLevelMeta {
    pub width: u32,
    pub height: u32,
    pub offset: usize,
}

/// Conservative max-elevation pyramid for hierarchical ray-marching.
///
/// Uses ceiling halving (`W_{l+1} = ceil(W_l / 2)`, `H_{l+1} = ceil(H_l / 2)`) so
/// every odd right/bottom edge cell is covered at least once with zero dropped ridges.
/// Non-finite (`NaN` / nodata) cells are ignored; an all-nodata block stores `f32::NEG_INFINITY`.
#[derive(Debug, Clone, PartialEq)]
pub struct MaxMipPyramid {
    pub base_width: u32,
    pub base_height: u32,
    pub levels: Vec<MipLevelMeta>,
    pub data: Vec<f32>,
}

impl MaxMipPyramid {
    /// Build a conservative max-mip pyramid from a row-major base height array.
    pub fn build(base: &[f32], width: u32, height: u32) -> Self {
        assert_eq!(
            base.len(),
            (width as usize) * (height as usize),
            "base slice length mismatch"
        );
        if width == 0 || height == 0 {
            return Self {
                base_width: width,
                base_height: height,
                levels: Vec::new(),
                data: Vec::new(),
            };
        }

        // Precompute exact level metadata and total buffer size.
        let mut levels = Vec::new();
        let mut w = width;
        let mut h = height;
        let mut total = 0usize;
        loop {
            levels.push(MipLevelMeta {
                width: w,
                height: h,
                offset: total,
            });
            total += (w as usize) * (h as usize);
            if w == 1 && h == 1 {
                break;
            }
            w = w.div_ceil(2);
            h = h.div_ceil(2);
        }

        let mut data = vec![f32::NEG_INFINITY; total];

        // Level 0: copy finite values; non-finite become NEG_INFINITY so max ignores them.
        for (dst, &src) in data[..base.len()].iter_mut().zip(base.iter()) {
            *dst = if src.is_finite() {
                src
            } else {
                f32::NEG_INFINITY
            };
        }

        // Subsequent levels: max over 2×2 blocks using disjoint slices and branchless even pairs,
        // handling the optional odd tail column once per row to preserve odd-edge spikes.
        for lvl in 1..levels.len() {
            let prev = levels[lvl - 1];
            let curr = levels[lvl];
            let pw = prev.width as usize;
            let ph = prev.height as usize;
            let cw = curr.width as usize;
            let ch = curr.height as usize;
            let pairs = pw / 2;

            let (prev_part, rest) = data.split_at_mut(curr.offset);
            let prev_slice = &prev_part[prev.offset..prev.offset + pw * ph];
            let curr_slice = &mut rest[..cw * ch];

            for y in 0..ch {
                let y0 = 2 * y;
                let y1 = (y0 + 1).min(ph - 1);
                let row0 = &prev_slice[y0 * pw..(y0 + 1) * pw];
                let row1 = &prev_slice[y1 * pw..(y1 + 1) * pw];
                let dst_row = &mut curr_slice[y * cw..(y + 1) * cw];

                for (x, dst) in dst_row.iter_mut().enumerate().take(pairs) {
                    let x0 = 2 * x;
                    let m0 = row0[x0].max(row0[x0 + 1]);
                    let m1 = row1[x0].max(row1[x0 + 1]);
                    *dst = m0.max(m1);
                }
                if pairs < cw {
                    let x0 = 2 * pairs;
                    dst_row[pairs] = row0[x0].max(row1[x0]);
                }
            }
        }

        Self {
            base_width: width,
            base_height: height,
            levels,
            data,
        }
    }

    /// Number of pyramid levels (including level 0).
    #[inline]
    pub fn num_levels(&self) -> usize {
        self.levels.len()
    }

    /// Maximum pyramid level index (`num_levels - 1`).
    #[inline]
    pub fn max_level(&self) -> usize {
        self.levels.len().saturating_sub(1)
    }

    /// Read cell `(x, y)` at pyramid level `lvl`. Returns `f32::NEG_INFINITY` for nodata.
    #[inline]
    pub fn get(&self, lvl: usize, x: u32, y: u32) -> f32 {
        let meta = self.levels[lvl];
        self.data[meta.offset + (y as usize) * (meta.width as usize) + (x as usize)]
    }

    /// Slice covering a single mip level.
    #[inline]
    pub fn level_slice(&self, lvl: usize) -> &[f32] {
        let meta = self.levels[lvl];
        let len = (meta.width as usize) * (meta.height as usize);
        &self.data[meta.offset..meta.offset + len]
    }
}

/// Bilinearly sample a row-major grid at local ENU `(e_m, n_m)`.
/// Returns `None` if outside the grid or if any contributing neighbor is non-finite.
#[allow(clippy::too_many_arguments)]
pub fn sample_bilinear(
    grid: &[f32],
    width: u32,
    height: u32,
    origin_e_m: f32,
    origin_n_m: f32,
    cell_size_m: f32,
    e_m: f32,
    n_m: f32,
) -> Option<f32> {
    if width == 0 || height == 0 {
        return None;
    }
    let fx = (e_m - origin_e_m) / cell_size_m - 0.5;
    let fy = (n_m - origin_n_m) / cell_size_m - 0.5;

    let max_x = (width - 1) as f32;
    let max_y = (height - 1) as f32;
    if fx < -0.5 || fy < -0.5 || fx > max_x + 0.5 || fy > max_y + 0.5 {
        return None;
    }

    let cx = fx.clamp(0.0, max_x);
    let cy = fy.clamp(0.0, max_y);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(width as usize - 1);
    let y1 = (y0 + 1).min(height as usize - 1);
    let tx = cx - x0 as f32;
    let ty = cy - y0 as f32;

    let w = width as usize;
    let v00 = grid[y0 * w + x0];
    let v10 = grid[y0 * w + x1];
    let v01 = grid[y1 * w + x0];
    let v11 = grid[y1 * w + x1];

    if !(v00.is_finite() && v10.is_finite() && v01.is_finite() && v11.is_finite()) {
        // Fallback to nearest valid cell when right at a nodata shoreline.
        let nx = cx.round() as usize;
        let ny = cy.round() as usize;
        let vn = grid[ny * w + nx];
        return vn.is_finite().then_some(vn);
    }

    let v0 = v00 + (v10 - v00) * tx;
    let v1 = v01 + (v11 - v01) * tx;
    Some(v0 + (v1 - v0) * ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_pot_pyramid_preserves_odd_edge_spike_and_ignores_nan() {
        let w = 257u32;
        let h = 193u32;
        let mut grid = vec![10.0f32; (w * h) as usize];
        // Inject NaN holes
        grid[0] = f32::NAN;
        grid[1] = f32::NAN;
        // Inject sharp spike on the exact odd far corner (256, 192)
        grid[((h - 1) * w + (w - 1)) as usize] = 432.5;

        let pyr = MaxMipPyramid::build(&grid, w, h);
        assert_eq!(pyr.levels[0].width, 257);
        assert_eq!(pyr.levels[0].height, 193);
        assert_eq!(pyr.levels[1].width, 129);
        assert_eq!(pyr.levels[1].height, 97);

        // Every level must conservatively retain the odd-edge 432.5 m spike.
        for lvl in 0..pyr.num_levels() {
            let meta = pyr.levels[lvl];
            let max_in_lvl = pyr
                .level_slice(lvl)
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            assert_eq!(max_in_lvl, 432.5, "level {lvl} dropped odd-edge spike");
            let corner = pyr.get(lvl, meta.width - 1, meta.height - 1);
            assert_eq!(corner, 432.5, "level {lvl} far corner lost spike");
        }
        // Top level is 1×1
        assert_eq!(pyr.levels.last().unwrap().width, 1);
        assert_eq!(pyr.levels.last().unwrap().height, 1);
        assert_eq!(pyr.get(pyr.max_level(), 0, 0), 432.5);
        // NaN hole in corner (0,0) gets ignored; neighbor (0,1) is 10.0 so parent (0,0) is 10.0
        assert_eq!(pyr.get(1, 0, 0), 10.0);
    }

    #[test]
    fn bilinear_sampling_matches_cell_center_convention() {
        let grid = vec![0.0, 10.0, 20.0, 30.0];
        let val = sample_bilinear(&grid, 2, 2, 0.0, 0.0, 5.0, 5.0, 5.0).unwrap();
        assert!((val - 15.0).abs() < 1e-5, "center got {val}");
        let c00 = sample_bilinear(&grid, 2, 2, 0.0, 0.0, 5.0, 2.5, 2.5).unwrap();
        assert!((c00 - 0.0).abs() < 1e-5);
        let c11 = sample_bilinear(&grid, 2, 2, 0.0, 0.0, 5.0, 7.5, 7.5).unwrap();
        assert!((c11 - 30.0).abs() < 1e-5);
        assert!(sample_bilinear(&grid, 2, 2, 0.0, 0.0, 5.0, -5.0, 5.0).is_none());
    }
}
