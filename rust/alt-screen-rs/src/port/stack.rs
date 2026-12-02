//! Stacks: `allocateStackSizes`, `visibleStackEntries` (`components/stack.ts`) and the `render` of `VStack` and
//! `HStack`. Shared with components-rs: copied from rust/components-rs/src/port.rs, with `visible` taking a viewport
//! height too.

use serde_json::Value;

use super::utils::{js_max as max, js_min as min, width_of};
use super::{Kind, R, World, layout::composite_tui_line};
use crate::js;

/// `Number.MAX_SAFE_INTEGER`.
pub(crate) const MAX_SAFE: f64 = ((1u64 << 53) - 1) as f64;

/// A `StackLayoutEntry`, with `visible` as the smallest viewport `(width, height)` it shows at.
pub(crate) struct Entry {
    pub(crate) component: usize,
    pub(crate) basis: Option<Value>,
    pub(crate) grow: Option<f64>,
    pub(crate) shrink: Option<f64>,
    pub(crate) min_size: Option<f64>,
    pub(crate) max_size: Option<f64>,
    pub(crate) visible: Option<(f64, f64)>,
}

impl Entry {
    pub(crate) fn plain(component: usize) -> Entry {
        Entry {
            component,
            basis: None,
            grow: None,
            shrink: None,
            min_size: None,
            max_size: None,
            visible: None,
        }
    }

    /// `typeof entry.basis === "number"`.
    pub(crate) fn number_basis(&self) -> Option<f64> {
        self.basis
            .as_ref()
            .filter(|b| b.is_number())
            .and_then(js::as_number)
    }

    /// `visibleStackEntries`' test.
    pub(crate) fn shows_at(&self, width: f64, height: f64) -> bool {
        self.visible.is_none_or(|(w, h)| width >= w && height >= h)
    }
}

fn clamp_size(size: f64, e: &Entry) -> f64 {
    let lo = max(0.0, e.min_size.unwrap_or(0.0).floor());
    let hi = max(lo, e.max_size.unwrap_or(MAX_SAFE).floor());
    max(lo, min(hi, max(0.0, size.floor())))
}

/// `distribute` (`components/stack.ts`).
fn distribute(sizes: &mut [f64], entries: &[&Entry], amount: f64, grow: bool) {
    let weight = |e: &Entry, size: f64| {
        if grow {
            e.grow.unwrap_or(0.0)
        } else {
            e.shrink.unwrap_or(1.0) * max(1.0, size)
        }
    };
    let mut remaining = amount;
    while remaining > 0.0 {
        let candidates: Vec<usize> = (0..entries.len())
            .filter(|&i| {
                let e = entries[i];
                if grow {
                    e.grow.unwrap_or(0.0) > 0.0 && sizes[i] < e.max_size.unwrap_or(MAX_SAFE)
                } else {
                    e.shrink.unwrap_or(1.0) > 0.0 && sizes[i] > e.min_size.unwrap_or(0.0)
                }
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        let total: f64 = candidates
            .iter()
            .map(|&i| weight(entries[i], sizes[i]))
            .sum();
        let mut distributed = 0.0;
        for &i in &candidates {
            if remaining <= 0.0 {
                break;
            }
            let e = entries[i];
            let proposed = max(1.0, (remaining * weight(e, sizes[i]) / total).floor());
            let capacity = if grow {
                e.max_size.unwrap_or(MAX_SAFE) - sizes[i]
            } else {
                sizes[i] - e.min_size.unwrap_or(0.0)
            };
            let delta = min(remaining, min(proposed, capacity));
            if delta <= 0.0 {
                continue;
            }
            sizes[i] += if grow { delta } else { -delta };
            remaining -= delta;
            distributed += delta;
        }
        if distributed == 0.0 {
            return;
        }
    }
}

/// Port of `allocateStackSizes` (`components/stack.ts`).
pub(crate) fn allocate_stack_sizes(
    entries: &[&Entry],
    intrinsic: &[f64],
    available: Option<f64>,
    gap: f64,
) -> Vec<f64> {
    let mut sizes: Vec<f64> = entries
        .iter()
        .zip(intrinsic)
        .map(|(e, &n)| {
            let basis = e
                .basis
                .as_ref()
                .filter(|b| b.as_str() != Some("auto"))
                .and_then(js::as_number);
            clamp_size(basis.unwrap_or(n), e)
        })
        .collect();
    let Some(available) = available else {
        return sizes;
    };
    let content = max(
        0.0,
        available.floor() - max(0.0, entries.len() as f64 - 1.0) * gap,
    );
    let total: f64 = sizes.iter().sum();
    if total < content {
        distribute(&mut sizes, entries, content - total, true);
    } else if total > content {
        distribute(&mut sizes, entries, total - content, false);
    }
    sizes
}

impl World {
    /// The visible entries of stack `id` at a viewport, as `(component, index into entries)`.
    pub(crate) fn visible_entries(&self, id: usize, width: f64, height: f64) -> Vec<usize> {
        match &self.nodes[id] {
            Kind::Stack { entries, .. } => (0..entries.len())
                .filter(|&i| entries[i].shows_at(width, height))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn allocate(
        &self,
        id: usize,
        visible: &[usize],
        intrinsic: &[f64],
        available: Option<f64>,
        gap: f64,
    ) -> Vec<f64> {
        let Kind::Stack { entries, .. } = &self.nodes[id] else {
            return Vec::new();
        };
        let entries: Vec<&Entry> = visible.iter().map(|&i| &entries[i]).collect();
        allocate_stack_sizes(&entries, intrinsic, available, gap)
    }

    pub(crate) fn stack_entry(&self, id: usize, index: usize) -> Option<&Entry> {
        match &self.nodes[id] {
            Kind::Stack { entries, .. } => entries.get(index),
            _ => None,
        }
    }

    /// `VStack.render` / `HStack.render`.
    pub(crate) fn render_stack(&mut self, id: usize, width: f64) -> R<Vec<String>> {
        let Kind::Stack {
            horizontal,
            gap,
            align,
            ..
        } = &self.nodes[id]
        else {
            return Ok(Vec::new());
        };
        let (horizontal, gap, align) = (*horizontal, *gap, align.clone());
        let safe = max(1.0, width);
        let visible = self.visible_entries(id, safe, MAX_SAFE);
        let comps: Vec<usize> = visible
            .iter()
            .filter_map(|&i| self.stack_entry(id, i).map(|e| e.component))
            .collect();
        if !horizontal {
            let mut rendered = Vec::new();
            for &c in &comps {
                rendered.push(self.render(c, safe)?);
            }
            let lens: Vec<f64> = rendered.iter().map(|l| l.len() as f64).collect();
            let sizes = self.allocate(id, &visible, &lens, None, gap);
            let mut lines = Vec::new();
            for (index, child) in rendered.iter().enumerate() {
                if index > 0 {
                    lines.extend(vec![String::new(); gap as usize]);
                }
                let size = sizes[index] as usize;
                let n = child.len().min(size);
                lines.extend(child.iter().take(size).cloned());
                lines.extend(vec![String::new(); size.saturating_sub(n)]);
            }
            return Ok(lines);
        }
        if comps.is_empty() {
            return Ok(Vec::new());
        }
        let mut intrinsic = Vec::new();
        for &c in &comps {
            intrinsic.push(
                self.render(c, safe)?
                    .iter()
                    .fold(0.0, |m, l| max(m, width_of(l))),
            );
        }
        let widths = self.allocate(id, &visible, &intrinsic, Some(safe), gap);
        let mut rendered = Vec::new();
        for (&c, &w) in comps.iter().zip(&widths) {
            rendered.push(if w == 0.0 {
                Default::default()
            } else {
                self.render(c, w)?
            });
        }
        let height = rendered.iter().map(|l| l.len()).max().unwrap_or(0);
        let mut result = vec![String::new(); height];
        let mut x = 0.0;
        for (lines, &child_width) in rendered.iter().zip(&widths) {
            let offset = match align.as_str() {
                "center" => (height - lines.len()) / 2,
                "end" => height - lines.len(),
                _ => 0,
            };
            for (row, line) in lines.iter().enumerate() {
                let target = row + offset;
                result[target] = composite_tui_line(&result[target], line, x, child_width, safe)?;
            }
            x += child_width + gap;
        }
        Ok(result)
    }
}
