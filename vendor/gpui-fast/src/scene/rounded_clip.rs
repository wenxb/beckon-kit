use super::{PaintOperation, Scene};
use crate::{Bounds, Corners, Pixels, Point, ScaledPixels};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

/// Identity-bearing GPU group clip. Reuse the same value in prepaint and paint.
#[derive(Debug, Clone, PartialEq)]
pub struct RoundedClip {
    /// Stable within a rendered subtree and its deferred draws.
    pub id: u64,
    /// Logical-pixel bounds; layout is unaffected.
    pub bounds: Bounds<Pixels>,
    /// Logical-pixel corner radii.
    pub radii: Corners<Pixels>,
}
const BACKDROP_SOURCE_CLIP_FLAG: u64 = 1 << 63;

impl RoundedClip {
    /// Create a scope. Maximum nesting is eight groups per window.
    pub fn new(bounds: Bounds<Pixels>, radii: Corners<Pixels>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            bounds,
            radii: radii.clamp_radii_for_quad_size(bounds.size),
        }
    }
    /// Restricts backdrop blurs inside this scope from sampling pixels outside its bounds.
    /// Used for the window surface clip so blurs cannot sample CSD shadows or outer keylines.
    pub fn with_backdrop_source_clip(mut self) -> Self {
        self.id |= BACKDROP_SOURCE_CLIP_FLAG;
        self
    }

    /// Exact application hit clipping, independently of native input regions.
    pub fn contains(&self, p: Point<Pixels>) -> bool {
        if !self.bounds.contains(&p) {
            return false;
        }
        let b = self.bounds;
        for (r, x, y, in_corner) in [
            (
                self.radii.top_left,
                b.left() + self.radii.top_left,
                b.top() + self.radii.top_left,
                p.x < b.left() + self.radii.top_left && p.y < b.top() + self.radii.top_left,
            ),
            (
                self.radii.top_right,
                b.right() - self.radii.top_right,
                b.top() + self.radii.top_right,
                p.x > b.right() - self.radii.top_right && p.y < b.top() + self.radii.top_right,
            ),
            (
                self.radii.bottom_left,
                b.left() + self.radii.bottom_left,
                b.bottom() - self.radii.bottom_left,
                p.x < b.left() + self.radii.bottom_left
                    && p.y > b.bottom() - self.radii.bottom_left,
            ),
            (
                self.radii.bottom_right,
                b.right() - self.radii.bottom_right,
                b.bottom() - self.radii.bottom_right,
                p.x > b.right() - self.radii.bottom_right
                    && p.y > b.bottom() - self.radii.bottom_right,
            ),
        ] {
            if in_corner {
                let dx = f32::from(p.x - x);
                let dy = f32::from(p.y - y);
                if dx * dx + dy * dy > f32::from(r).powi(2) {
                    return false;
                }
            }
        }
        true
    }
}

/// Ordered render barrier. All primitives, including text and blur, lie between these barriers.
#[derive(Debug, Clone, Copy)]
pub struct RoundedClipBoundary {
    /// Scene order.
    pub order: u32,
    /// Device-space clip rectangle.
    pub bounds: Bounds<ScaledPixels>,
    /// Device-space radii.
    pub radii: Corners<ScaledPixels>,
    /// Begin saves background; end applies coverage once to the whole group.
    pub begin: bool,
    /// Backdrop blurs inside this scope only sample pixels within `bounds`.
    pub clip_backdrop_source: bool,
}

impl Scene {
    pub(crate) fn push_rounded_clip(&mut self, clip: &RoundedClip, scale: f32) {
        let scaled_clip = if let Some((anchor_sp, s)) = self.paint_scale
            && (s - 1.0).abs() > 1e-4
        {
            let inv = if scale > 0.0 { 1.0 / scale } else { 1.0 };
            let anchor_px = crate::point(
                crate::px(anchor_sp.x.0 * inv),
                crate::px(anchor_sp.y.0 * inv),
            );
            RoundedClip {
                id: clip.id,
                bounds: crate::Bounds {
                    origin: anchor_px + (clip.bounds.origin - anchor_px) * s,
                    size: crate::size(clip.bounds.size.width * s, clip.bounds.size.height * s),
                },
                radii: crate::Corners {
                    top_left: clip.radii.top_left * s,
                    top_right: clip.radii.top_right * s,
                    bottom_right: clip.radii.bottom_right * s,
                    bottom_left: clip.radii.bottom_left * s,
                },
            }
        } else {
            clip.clone()
        };
        self.paint_operations
            .push(PaintOperation::StartRoundedClip(scaled_clip, scale));
    }
    pub(crate) fn pop_rounded_clip(&mut self) {
        self.paint_operations.push(PaintOperation::EndRoundedClip);
    }

    /// Deferred content rejoins its original group before coverage is applied. Keeping
    /// identity in paint operations also makes cached subtree replay independent of indices.
    pub(super) fn finish_rounded_clips(&mut self) {
        if !self
            .paint_operations
            .iter()
            .any(|o| matches!(o, PaintOperation::StartRoundedClip(..)))
        {
            return;
        }
        let (resolved, original) = self.take_coalesced_rounded_clip_operations();
        let layers = std::mem::take(&mut self.layers);
        let fast_popups = std::mem::take(&mut self.fast_popups);
        let sort_scratch = std::mem::take(&mut self.sort_scratch);
        let fast_rounded_clip = std::mem::take(&mut self.fast_rounded_clip);
        let animations = std::mem::take(&mut self.animations);
        let fast_purpose = std::mem::take(&mut self.fast_purpose);
        self.clear();
        self.layers = layers;
        self.fast_popups = fast_popups;
        self.sort_scratch = sort_scratch;
        self.fast_rounded_clip = fast_rounded_clip;
        self.animations = animations;
        self.fast_purpose = fast_purpose;
        if let Some(operations) = resolved {
            let mut clip_stack = Vec::new();
            for operation in operations {
                match operation {
                    PaintOperation::Primitive(p) => self.insert_primitive(p),
                    PaintOperation::StartLayer(b) => self.push_layer(b),
                    PaintOperation::EndLayer => self.pop_layer(),
                    PaintOperation::FastRoundedClip(fast_clip) => {
                        crate::fast::rounded_clip::record(self, fast_clip)
                    }
                    PaintOperation::StartRoundedClip(clip, scale) => {
                        let boundary = RoundedClipBoundary {
                            order: 0,
                            bounds: clip.bounds.scale(scale),
                            radii: clip.radii.scale(scale),
                            begin: true,
                            clip_backdrop_source: clip.id & BACKDROP_SOURCE_CLIP_FLAG != 0,
                        };
                        self.insert_clip_boundary(boundary);
                        clip_stack.push(boundary);
                    }
                    PaintOperation::EndRoundedClip => {
                        let boundary = clip_stack.pop().expect("balanced rounded clip");
                        self.insert_clip_boundary(RoundedClipBoundary {
                            begin: false,
                            ..boundary
                        });
                    }
                }
            }
            assert!(clip_stack.is_empty(), "balanced rounded clip");
        }
        self.paint_operations = original;
    }

    pub(super) fn take_coalesced_rounded_clip_operations(
        &mut self,
    ) -> (Option<Vec<PaintOperation>>, Vec<PaintOperation>) {
        let original = std::mem::take(&mut self.paint_operations);
        if !original
            .iter()
            .any(|o| matches!(o, PaintOperation::StartRoundedClip(..)))
        {
            return (None, original);
        }
        (Some(coalesce_rounded_clip_groups(&original)), original)
    }

    pub(crate) fn insert_clip_boundary(&mut self, mut boundary: RoundedClipBoundary) {
        let raw = self.next_clip_boundary_order();
        let band = crate::fast::beyond_window::bands::band_at(self, self.paint_operations.len());
        boundary.order = raw + (band << crate::fast::beyond_window::bands::BAND_SHIFT);
        self.rounded_clips.push(boundary);
    }
}

fn coalesce_rounded_clip_groups(operations: &[PaintOperation]) -> Vec<PaintOperation> {
    enum Item {
        Operation(PaintOperation),
        Group(u64),
    }
    struct Group {
        clip: RoundedClip,
        scale: f32,
        items: Vec<Item>,
    }
    let mut groups: HashMap<u64, Group> = HashMap::new();
    let mut root = Vec::new();
    let mut stack = Vec::new();
    for op in operations.iter().cloned() {
        match op {
            PaintOperation::StartRoundedClip(clip, scale) => {
                let id = clip.id;
                if !groups.contains_key(&id) {
                    let item = Item::Group(id);
                    if let Some(parent) = stack.last() {
                        groups.get_mut(parent).unwrap().items.push(item);
                    } else {
                        root.push(item);
                    }
                    groups.insert(
                        id,
                        Group {
                            clip,
                            scale,
                            items: Vec::new(),
                        },
                    );
                }
                stack.push(id);
            }
            PaintOperation::EndRoundedClip => {
                stack.pop().expect("balanced rounded clip");
            }
            op => {
                let item = Item::Operation(op);
                if let Some(parent) = stack.last() {
                    groups.get_mut(parent).unwrap().items.push(item);
                } else {
                    root.push(item);
                }
            }
        }
    }
    assert!(stack.is_empty(), "balanced rounded clip");
    fn flatten(items: Vec<Item>, groups: &mut HashMap<u64, Group>, out: &mut Vec<PaintOperation>) {
        for item in items {
            match item {
                Item::Operation(op) => out.push(op),
                Item::Group(id) => {
                    let group = groups.remove(&id).unwrap();
                    out.push(PaintOperation::StartRoundedClip(group.clip, group.scale));
                    flatten(group.items, groups, out);
                    out.push(PaintOperation::EndRoundedClip);
                }
            }
        }
    }
    let mut out = Vec::with_capacity(operations.len());
    flatten(root, &mut groups, &mut out);
    out
}
